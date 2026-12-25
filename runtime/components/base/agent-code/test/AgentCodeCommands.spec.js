// The Agent Code command pipeline and settings (plans/agent-code/02-Orchestration.md section 1, 10-Web-UI.md section 9):
// a command writes its thread, a change and a receipt in one transaction, and the same commandId answers the stored
// receipt again and writes nothing; another user's thread is not found to them, and a user with no AgentCodeUse is
// refused. A client setting is checked against the schema before it is stored, and a server setting needs
// AgentCodeAdmin. Server settings and policies are instance preferences (plans/archive/Data-Model-Review.md M4, #23): rows
// code.server.<name> and code.policy.<name>, with who changed them, checked against the schema again when read.
// Run: ./moq test agent-code --spec AgentCodeCommands
const CMD = "org.moqui.code.CommandServices.dispatch#Command"
const SET = "org.moqui.code.SettingsServices."
const OWNER = "AGENT_CODE_SPEC_OWNER"
const OTHER = "AGENT_CODE_SPEC_OTHER"
const STRANGER = "AGENT_CODE_SPEC_STRANGER"
const ADMIN = "AGENT_CODE_SPEC_ADMIN"
const ADMIN_GROUP = "AGENT_CODE_SPEC_ADMINS"
const HOST = "AGENT_CODE_SPEC_HOST"
const PREFERENCE = "moqui.server.InstancePreference"
const FETCH_KEY = "code.server.automaticGitFetchInterval"
const POLICY_KEY = "code.policy.limits.maxRuntimeMode"
const DEFAULT_MODE_KEY = "code.server.defaultRuntimeMode"
const EFFECT = "moqui.agent.code.AgentCodeEffect"
const SEALED = "user-facade/authz@sealed-permissions"
const THREAD = "agcspec-thread-1"
const THREAD2 = "agcspec-thread-2"

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
function makeUser(userId, group) {
    sys(() => {
        if (ec.entity.find("moqui.security.UserAccount").condition("userId", userId).count() == 0) {
            const account = ec.entity.makeValue("moqui.security.UserAccount")
            account.setFields({userId, username: userId.toLowerCase(), userFullName: userId, disabled: "N"}, true, null, null)
            account.create()
        }
        if (group && ec.entity.find("moqui.security.UserGroupMember").condition("userGroupId", group).condition("userId", userId).count() == 0) {
            const member = ec.entity.makeValue("moqui.security.UserGroupMember")
            member.setFields({userGroupId: group, userId, fromDate: ec.user.nowTimestamp}, true, null, null)
            member.create()
        }
    })
}
// A service call as `userId`, signed in a minute ago (or that many): its result and its errors.
function as(userId, name, parameters, minutes = 1) {
    ec.user.internalLoginUser(userId.toLowerCase())
    signedInAgo(minutes)
    try {
        const result = ec.service.sync().name(name).parameters(parameters).call() || {}
        return {result, errors: ec.message.errorsString}
    } catch (err) {
        return {result: {}, errors: String(err.message || err)}
    } finally {
        ec.message.clearAll()
        ec.user.logoutUser()
    }
}
function clean() {
    sys(() => {
        for (const entity of ["moqui.agent.code.AgentRunOutput", "moqui.agent.code.AgentRunRecord"])
            ec.entity.find(entity).condition("runId", "like", "agcspec-%").deleteAll()
        for (const entity of ["moqui.agent.code.AgentCodeChange", EFFECT, "moqui.agent.code.AgentConversationUser"])
            ec.entity.find(entity).condition("conversationId", "in", [THREAD, THREAD2, "agcspec-run-thread"]).deleteAll()
        ec.entity.find("moqui.agent.code.AgentCodeCommand").condition("commandId", "like", "agcspec-%").deleteAll()
        ec.entity.find("moqui.agent.AgentConversation").condition("conversationId", "in", [THREAD, THREAD2, "agcspec-run-thread"]).deleteAll()
        ec.entity.find("moqui.security.UserPreference").condition("userId", OWNER).condition("preferenceKey", "like", "code.%").deleteAll()
        ec.entity.find(PREFERENCE).condition("settingKey", "in", [FETCH_KEY, POLICY_KEY, DEFAULT_MODE_KEY]).deleteAll()
    })
}

spec({
    setupSpec() {
        makeUser(OWNER, "AGENT_CODE_USERS")
        makeUser(OTHER, "AGENT_CODE_USERS")
        makeUser(STRANGER, null)
        ec.resource.script("component://framework/test/GrantFixtures.js").install(() => {
            sys(() => {
                if (ec.entity.find("moqui.security.UserGroup").condition("userGroupId", ADMIN_GROUP).count() == 0) {
                    const group = ec.entity.makeValue("moqui.security.UserGroup")
                    group.setFields({userGroupId: ADMIN_GROUP, description: "Spec Agent Code and settings administrators"}, true, null, null)
                    group.create()
                    for (const userPermissionId of ["AgentCodeUse", "AgentCodeAdmin", "ADMIN_SETTINGS_MANAGE"]) {
                        const grant = ec.entity.makeValue("moqui.security.UserGroupPermission")
                        grant.setFields({userGroupId: ADMIN_GROUP, userPermissionId, fromDate: ec.user.nowTimestamp}, true, null, null)
                        grant.setSequencedIdPrimary()
                        grant.create()
                    }
                }
            })
            // the users group gives the services, the spec group the permissions
            makeUser(ADMIN, "AGENT_CODE_USERS")
            makeUser(ADMIN, ADMIN_GROUP)
            // AgentCodeHost is sealed, so only a holder makes another: the seal is off for this one membership
            const sealed = String(ec.factory.getConfValue(SEALED)).split(",")
            withConf(SEALED, sealed.filter(id => id.trim() != "AgentCodeHost").join(","), () => makeUser(HOST, "AGENT_CODE_HOSTS"))
        })
        clean()
    },
    cleanupSpec() {
        clean()
    }
})

feature("a command writes once and replays its receipt; another user's thread is not found, and no AgentCodeUse is refused", {
    when() {
        const create = {type: "thread.create", commandId: "agcspec-create-1", threadId: THREAD, title: "Spec thread"}
        const first = as(OWNER, CMD, {command: create})
        const again = as(OWNER, CMD, {command: create})
        const changes = sys(() => ec.entity.find("moqui.agent.code.AgentCodeChange").condition("conversationId", THREAD).count())
        const numbered = as(OWNER, CMD, {command: {type: "thread.create", commandId: "agcspec-create-5", threadId: "987654321"}})
        const retitle = as(OWNER, CMD, {
            command: {type: "thread.metadata.update", commandId: "agcspec-title-1", threadId: THREAD, regenerateTitle: true}
        })
        const effects = sys(() => ec.entity.find(EFFECT).condition("conversationId", THREAD).count())
        const pinByOther = as(OTHER, CMD, {command: {type: "thread.pin", commandId: "agcspec-pin-1", threadId: THREAD}})
        const sameIdByOther = as(OTHER, CMD, {command: create})
        const stranger = as(STRANGER, CMD, {command: {type: "thread.create", commandId: "agcspec-create-2"}})
        const snapshot = as(OWNER, "org.moqui.code.ShellServices.get#ShellSnapshot", {})
        return {first, again, changes, numbered, retitle, effects, pinByOther, sameIdByOther, stranger, snapshot}
    },
    then({first, again, changes, numbered, retitle, effects, pinByOther, sameIdByOther, stranger, snapshot}) {
        first.errors == ""
        first.result.result.threadId == THREAD
        first.result.replayed == false
        again.result.replayed == true
        again.result.sequence == first.result.sequence
        changes == 1
        // a number is the server's to give, and an effect no handler runs is not queued
        numbered.result.errorCode == "invalid_command"
        retitle.result.errorCode == "invalid_command"
        retitle.errors.includes("give the title")
        effects == 0
        pinByOther.result.errorCode == "not_found"
        sameIdByOther.result.errorCode == "conflict"
        stranger.errors != ""
        snapshot.result.snapshot.threads.some(thread => thread.id == THREAD && thread.title == "Spec thread")
    }
})

feature("the daily clean deletes an effect that failed for good 30 days after its last try, and keeps a later one", {
    when() {
        const day = 24 * 60 * 60 * 1000
        return sys(() => {
            for (const [effectId, days] of [["agcspec-old", 31], ["agcspec-new", 29]]) {
                const row = ec.entity.makeValue(EFFECT)
                row.setFields({effectId, conversationId: THREAD, effectType: "agcspec", statusId: "AgceFailed",
                    lastAttemptDate: String(Date.now() - days * day)}, true, null, null)
                row.create()
            }
            ec.service.sync().name("org.moqui.code.EffectServices.clean#AgentCodeFeed").call()
            const errors = ec.message.errorsString
            const left = Array.from(ec.entity.find(EFFECT).condition("conversationId", THREAD).list()).map(row => row.effectId)
            return {errors, left: left.join(",")}
        })
    },
    then({errors, left}) {
        errors == ""
        left == "agcspec-new"
    }
})

feature("a client setting is checked against the schema, and a server setting needs AgentCodeAdmin", {
    when() {
        const stored = as(OWNER, SET + "update#Settings", {kind: "client", patch: {boringSidebarEnabled: true}})
        const wrongType = as(OWNER, SET + "update#Settings", {kind: "client", patch: {appearanceContrast: "loud"}})
        const unknown = as(OWNER, SET + "update#Settings", {kind: "client", patch: {noSuchSetting: 1}})
        const server = as(OWNER, SET + "update#Settings", {kind: "server", patch: {automaticGitFetchInterval: 60}})
        const read = as(OWNER, SET + "get#Settings", {kind: "client"})
        return {stored, wrongType, unknown, server, read}
    },
    then({stored, wrongType, unknown, server, read}) {
        stored.errors == ""
        wrongType.errors.includes("appearanceContrast")
        unknown.errors.includes("noSuchSetting")
        server.errors != ""
        read.result.settings.boringSidebarEnabled == true
        read.result.settings.appearanceContrast == 100
    }
})

feature("a server setting and a policy are instance preference rows, and a stored value the schema does not take is passed over", {
    when() {
        const pref = settingKey => sys(() => ec.entity.find(PREFERENCE).condition("settingKey", settingKey).useCache(false).one())
        // the instance's settings ask for a recent sign-in, a default restored too; the user's own do not
        const asked = [["server", "automaticGitFetchInterval"], ["policy", "limits.maxRuntimeMode"]].map(([kind, name]) =>
            as(ADMIN, SET + "update#Settings", {kind, patch: {[name]: null}}, 6))
        const own = as(ADMIN, SET + "update#Settings", {kind: "client", patch: {boringSidebarEnabled: true}}, 6)
        const stored = as(ADMIN, SET + "update#Settings", {kind: "server", patch: {automaticGitFetchInterval: 60}})
        const policy = as(ADMIN, SET + "update#Settings", {kind: "policy", patch: {"limits.maxRuntimeMode": "read-only"}})
        const fetchRow = pref(FETCH_KEY)?.getMap()
        const policyRow = pref(POLICY_KEY)?.getMap()
        const read = as(OWNER, SET + "get#Settings", {kind: "server"})
        // the instance settings take any JSON in a registered preference: Agent Code checks it again when it reads it
        const cleared = as(ADMIN, SET + "update#Settings", {kind: "server", patch: {automaticGitFetchInterval: null}})
        const gone = pref(FETCH_KEY) == null
        const generic = "org.moqui.admin.ConfigurationServices.store#InstancePreference"
        const notJson = as(ADMIN, generic, {settingKey: FETCH_KEY, value: "sixty", expectedRevision: "", reason: "spec"})
        const wrongType = as(ADMIN, generic, {settingKey: FETCH_KEY, value: '"wide"', expectedRevision: "", reason: "spec"})
        const passedOver = as(OWNER, SET + "get#Settings", {kind: "server"})
        return {asked, own, stored, policy, fetchRow, policyRow, read, cleared, gone, notJson, wrongType, passedOver}
    },
    then({asked, own, stored, policy, fetchRow, policyRow, read, cleared, gone, notJson, wrongType, passedOver}) {
        asked.every(found => found.errors.includes("Confirm it is you"))
        own.errors == ""
        stored.errors == ""
        policy.errors == ""
        fetchRow.preferenceValue == "60"
        fetchRow.changedByUserId == ADMIN
        fetchRow.changedDate != null
        policyRow.preferenceValue == '"read-only"'
        read.result.settings.automaticGitFetchInterval == 60
        cleared.errors == ""
        gone
        notJson.result.reasonCode == "VALUE_INVALID"
        wrongType.errors == ""
        wrongType.result.applied == true
        passedOver.result.settings.automaticGitFetchInterval == 30
    }
})

feature("a policy is written through Agent Code alone, and a stored one the schema does not take allows the least", {
    when() {
        const generic = as(ADMIN, "org.moqui.admin.ConfigurationServices.store#InstancePreference", {
            settingKey: POLICY_KEY,
            value: '"auto"',
            expectedRevision: "",
            reason: "spec"
        })
        // a row the schema does not take, as a direct write or an older member could leave it
        sys(() => {
            const row = ec.entity.makeValue(PREFERENCE)
            row.setFields({settingKey: POLICY_KEY, preferenceValue: '"wide"'}, true, null, null)
            row.createOrUpdate()
        })
        const above = as(OWNER, CMD, {
            command: {type: "thread.create", commandId: "agcspec-create-3", threadId: THREAD2, runtimeMode: "approval-required"}
        })
        const lowest = as(OWNER, CMD, {
            command: {type: "thread.create", commandId: "agcspec-create-4", threadId: THREAD2, runtimeMode: "read-only"}
        })
        return {generic, above, lowest}
    },
    then({generic, above, lowest}) {
        generic.result.reasonCode == "NOT_REGISTERED"
        above.errors.includes("above the limit")
        lowest.errors == ""
    }
})

feature("full-access is refused without AgentCodeHost, for a new thread and an existing one, and a default of it is lowered", {
    when() {
        clean()
        let n = 0
        const command = (userId, fields) => as(userId, CMD, {command: {commandId: `agcspec-full-${++n}`, threadId: THREAD, ...fields}})
        const modeOf = threadId => sys(() => ec.entity.find("moqui.agent.AgentConversation").condition("conversationId", threadId).one()?.runtimeModeEnumId ?? null)
        const created = command(OWNER, {type: "thread.create", runtimeMode: "full-access"})
        const afterRefusal = modeOf(THREAD)
        command(OWNER, {type: "thread.create", runtimeMode: "auto-accept-edits"})
        const raised = command(OWNER, {type: "thread.runtime-mode.set", runtimeMode: "full-access"})
        const afterRaise = modeOf(THREAD)
        const byHost = command(HOST, {type: "thread.create", threadId: THREAD2, runtimeMode: "approval-required"})
        const hostRaised = command(HOST, {type: "thread.runtime-mode.set", threadId: THREAD2, runtimeMode: "full-access"})
        const hostMode = modeOf(THREAD2)
        clean()
        sys(() => {
            const row = ec.entity.makeValue(PREFERENCE)
            row.setFields({settingKey: DEFAULT_MODE_KEY, preferenceValue: '"full-access"'}, true, null, null)
            row.createOrUpdate()
        })
        const byDefault = command(OWNER, {type: "thread.create"})
        const defaultMode = modeOf(THREAD)
        const hostByDefault = command(HOST, {type: "thread.create", threadId: THREAD2})
        const hostDefaultMode = modeOf(THREAD2)
        clean()
        return {created, afterRefusal, raised, afterRaise, byHost, hostRaised, hostMode, byDefault, defaultMode, hostByDefault, hostDefaultMode}
    },
    then({created, afterRefusal, raised, afterRaise, byHost, hostRaised, hostMode, byDefault, defaultMode, hostByDefault, hostDefaultMode}) {
        created.errors.includes("AgentCodeHost")
        afterRefusal == null
        raised.errors.includes("AgentCodeHost")
        afterRaise == "AgrmAutoEdits"
        byHost.errors == ""
        hostRaised.errors == ""
        hostMode == "AgrmFull"
        byDefault.errors == ""
        defaultMode == "AgrmApproval"
        hostByDefault.errors == ""
        hostDefaultMode == "AgrmFull"
    }
})

feature("while the /agentws switch is off the services refuse, though the user holds AgentCodeUse", {
    when() {
        return withConf("webapp-list/webapp[webroot]/endpoint[/agentws]@enabled", "false", () => ({
            snapshot: as(OWNER, "org.moqui.code.ShellServices.get#ShellSnapshot", {}),
            settings: as(OWNER, SET + "get#Settings", {kind: "client"}),
            descriptor: as(OWNER, "org.moqui.code.ShellServices.get#Descriptor", {}),
        }))
    },
    then({snapshot, settings, descriptor}) {
        snapshot.errors.includes("Agent Code is off")
        snapshot.result.snapshot == null
        settings.errors.includes("Agent Code is off")
        descriptor.errors.includes("Agent Code is off")
    }
})

feature("run outputs belong to the recorder and an administrator can only read another user's runs", {
    when() {
        const api = "org.moqui.code.RunDatasetServices."
        const runId = "agcspec-run"
        const projectId = "agcspec-project"
        const threadId = "agcspec-run-thread"
        const thread = as(OWNER, CMD, {command: {type: "thread.create", commandId: "agcspec-run-create", threadId, title: "Run", runtimeMode: "read-only"}})
        const run = {runId, projectId, userId: OTHER, conversationId: threadId, outputs: [{contentText: "original"}]}
        const record = (user, data) => as(user, api + "record#AgentRun", {run: data})
        const get = user => as(user, api + "get#AgentRun", {runId})
        const list = user => as(user, api + "list#AgentRuns", {projectId, limit: 1})
        const first = record(OWNER, run)
        const retry = record(OWNER, run)
        const update = record(OWNER, {runId, purpose: "updated"})
        const denied = record(OTHER, {runId, purpose: "replaced"})
        const adminWrite = record(ADMIN, {runId, outputs: [{contentText: "admin"}]})
        const foreignThread = record(OTHER, {...run, runId: "agcspec-foreign"})
        const oversized = record(OWNER, {runId, outputs: Array.from({length: 257}, () => ({contentText: "x"}))})
        const badDigest = record(OWNER, {runId, outputs: [{contentText: "altered", sha256: "wrong"}]})
        const result = {thread, first, retry, update, denied, adminWrite, foreignThread, oversized, badDigest, owner: get(OWNER), admin: get(ADMIN),
            other: get(OTHER), hidden: list(OTHER), visible: list(ADMIN)}
        record(OTHER, {runId: "agcspec-second", projectId})
        return {...result, filtered: list(OWNER)}
    },
    then({thread, first, retry, update, denied, adminWrite, foreignThread, oversized, badDigest, owner, admin, other, hidden, visible, filtered}) {
        thread.errors == ""
        first.errors == ""
        first.result.storedOutputs == 1
        retry.result.skippedDuplicates == 1
        update.errors == ""
        denied.errors != ""
        adminWrite.errors != ""
        foreignThread.errors != ""
        oversized.errors != ""
        badDigest.errors != ""
        owner.result.run.userId == OWNER
        owner.result.run.purpose == "updated"
        owner.result.outputs.length == 1
        admin.result.outputs[0].contentText == "original"
        other.errors != ""
        hidden.result.runs.length == 0
        visible.result.runs[0].userId == OWNER
        filtered.result.runs[0].userId == OWNER
    }
})

feature("simultaneous appends serialize on the run and a competing user cannot take ownership", {
    when() {
        const api = "org.moqui.code.RunDatasetServices."
        const runId = "agcspec-concurrent"
        const created = as(OWNER, api + "record#AgentRun", {run: {runId}})
        const writes = parallel(3, (n, args) => {
            ec.user.internalLoginUser(args.users[n].toLowerCase())
            try {
                const run = {runId: args.runId, outputs: [{contentText: "worker-" + n}]}
                const result = ec.service.sync().name(args.service).parameters({run}).call()
                return result && result.storedOutputs == 1 && !ec.message.hasError()
            } catch (err) {
                return false
            } finally {
                ec.message.clearAll()
                ec.user.logoutUser()
            }
        }, {users: [OWNER, OTHER, OWNER], runId, service: api + "record#AgentRun"}, {transaction: false})
        return {created, writes, read: as(OWNER, api + "get#AgentRun", {runId})}
    },
    then({created, writes, read}) {
        created.errors == ""
        writes[0] == true
        writes[1] == false
        writes[2] == true
        read.result.run.userId == OWNER
        read.result.outputs.length == 2
        read.result.outputs.every(output => output.contentText != "worker-1")
    }
})
