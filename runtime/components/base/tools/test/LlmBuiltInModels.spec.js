// System › LLM and Agents › Models › Built-in (plans/archive/Machine-Learning.md §2.4, D13;
// org.moqui.agent.LocalModelServices, crates/moqui-llm/src/local/admin.rs): the page renders once in qvt with the
// hardware, the catalog's Qwen3 text models with their licences and a fit mark; reading it is AgentAdmin's, and Remove
// and Add from disk also need ML_MODEL_ADMIN, whose holder reaches the services' own checks (a model that is not here,
// a directory outside the models' roots); a catalog model's files location is ML_MODEL_ADMIN's, checked, and cleared
// by an empty one. A catalog model's Set up page (BuiltInModel, crates/moqui-llm/src/local/admin_setup.rs): the settings
// its entry offers set one at a time, refused outside their range or choices, and cleared; where it would load (the
// plan's answer, or why there is none yet) and the GPU helper it wants; an LlmModel for agents made from a chat model,
// and refused when one names it. Run: ./moq test tools --spec LlmBuiltInModels
const SERVICES = "org.moqui.agent.LocalModelServices."
// an AgentAdmin holder with ML_MODEL_ADMIN and one without; the framework ships neither
const ADMIN_ID = "SPEC_ML_ADMIN", ADMIN_NAME = "spec.ml.admin"
const VIEWER_ID = "SPEC_ML_VIEWER", VIEWER_NAME = "spec.ml.viewer"
// a user with neither permission, whom the setup services refuse
const NOBODY_ID = "SPEC_ML_NOBODY", NOBODY_NAME = "spec.ml.nobody"
const ADMINS = "SPEC_ML_ADMINS", VIEWERS = "SPEC_ML_VIEWERS"
const systemRoot = "component://tools/screen/System.xml"
// Qwen4 offers its placement and sampling settings and wants the CUDA helper; a small Qwen3 chat model gets the model
// for agents (the dev conf's qwen4 model names Qwen4 already)
const QWEN4 = "qwen4-35b-a3b-ud-q4_k_xl", SMALL_CHAT = "qwen3-1.7b-q8_0"

// the services' own checks (AgentAdmin, ML_MODEL_ADMIN): artifact authorization, which grants these services through
// the System screens to ADMIN alone, is left aside so the checks are what decides
function call(verb, params) {
    ec.artifactExecution.disableAuthz()
    let out
    try { out = ec.service.sync().name(SERVICES + verb).parameters(params).call() || {} } finally { ec.artifactExecution.enableAuthz() }
    const errors = ec.message.getErrorsString()
    ec.message.clearAll()
    return Object.assign({}, out, {errors})
}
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
    ec.entity.find("moqui.security.UserGroupMember").condition("userGroupId", "in", [ADMINS, VIEWERS]).deleteAll()
    ec.entity.find("moqui.security.UserGroupPermission").condition("userGroupId", "in", [ADMINS, VIEWERS]).deleteAll()
    ec.entity.find("moqui.security.UserGroup").condition("userGroupId", "in", [ADMINS, VIEWERS]).deleteAll()
    ec.entity.find("moqui.security.UserAccount").condition("userId", "in", [ADMIN_ID, VIEWER_ID, NOBODY_ID]).deleteAll()
    ec.artifactExecution.enableAuthz()
}

spec({
    stepwise: true,
    setupSpec() {
        login("john.doe")
        removeAll()
        ec.artifactExecution.disableAuthz()
        const make = (entity, fields) => { const value = ec.entity.makeValue(entity); value.setFields(fields, true, null, null); value.create() }
        make("moqui.security.UserAccount", {userId: ADMIN_ID, username: ADMIN_NAME, userFullName: "Spec ML Admin"})
        make("moqui.security.UserAccount", {userId: VIEWER_ID, username: VIEWER_NAME, userFullName: "Spec ML Viewer"})
        make("moqui.security.UserAccount", {userId: NOBODY_ID, username: NOBODY_NAME, userFullName: "Spec ML Nobody"})
        make("moqui.security.UserGroup", {userGroupId: ADMINS, description: "Spec built-in model administrators"})
        make("moqui.security.UserGroup", {userGroupId: VIEWERS, description: "Spec agent administrators"})
        for (const [group, permission] of [[ADMINS, "AgentAdmin"], [ADMINS, "ML_MODEL_ADMIN"], [VIEWERS, "AgentAdmin"]]) {
            make("moqui.security.UserGroupPermission", {userGroupId: group, userPermissionId: permission, fromDate: ec.user.nowTimestamp})
        }
        make("moqui.security.UserGroupMember", {userGroupId: ADMINS, userId: ADMIN_ID, fromDate: ec.user.nowTimestamp})
        make("moqui.security.UserGroupMember", {userGroupId: VIEWERS, userId: VIEWER_ID, fromDate: ec.user.nowTimestamp})
        ec.artifactExecution.enableAuthz()
    },
    cleanupSpec() {
        ec.message.clearErrors()
        assert.ok(ec.user.internalLoginUser("john.doe"))
        removeAll()
    },
})

feature("System › LLM and Agents › Models › Built-in shows the hardware, the catalog with licences, and a fit mark", {
    when() {
        const test = ec.screen.makeTest().rootScreen(systemRoot).renderMode("qvt").withStaticData()
        // a stand-in for what the user's last Try of a text to speech model said, where there is none
        const spoken = ec.resource.getLocationReference("runtime://tmp/ml-try/" + String(ec.resource.digestText(String(ec.user.userId))).substring(0, 32) + ".wav")
        const had = spoken.exists
        if (!had) spoken.putText("RIFF")
        let page
        try { page = test.render("Llm/Models/BuiltIn", {lastStandalone: "true"}, null) } finally { if (!had) spoken.delete() }
        const errors = Array.from(page.errorMessages || []).join(" | ")
        ec.message.clearErrors()
        return {errors, output: String(page.output || "")}
    },
    then({errors, output}) {
        errors == ""
        !output.includes("Error rendering") && !output.includes("Exception in render")
        output.includes("Hardware") && output.includes("Cores") && output.includes("Built with")
        output.includes("qwen3-embedding-0.6b") && output.includes("qwen3-reranker-0.6b")
        output.includes("code Apache-2.0, weights Apache-2.0")
        /Fits|Tight|Too large/.test(output)
        // the screen's own transitions, not a page beside it; the audio with its time, so that a new one is played and not the one the page has
        /<audio [^>]*src="[^"]*\/BuiltIn\/tryAudio\?v=\d+"/.test(output)
        /<form [^>]*action="[^"]*\/BuiltIn\/speakStream"/.test(output)
    }
})

feature("Remove and Add from disk need ML_MODEL_ADMIN besides AgentAdmin, which reads the page", {
    when() {
        const remove = {localModelId: "spec-no-such-model"}
        const add = {localModelId: "spec-outside", location: "/etc", mode: "embed", scriptLocation: "component://framework/ml/qwen3_embed.js"}
        const viewer = asUser(VIEWER_NAME, () => ({page: call("get#BuiltInModels", {}), remove: call("remove#LocalModel", remove),
            add: call("add#LocalModel", add)}))
        const admin = asUser(ADMIN_NAME, () => ({page: call("get#BuiltInModels", {}), remove: call("remove#LocalModel", remove),
            add: call("add#LocalModel", add)}))
        const row = ec.entity.find("moqui.llm.LlmLocalModel").condition("localModelId", "spec-outside").disableAuthz().one()
        return {viewer, admin, row}
    },
    then({viewer, admin, row}) {
        viewer.page.errors == "" && viewer.page.mayManage == false
        Array.from(viewer.page.catalogList || []).some(model => model.localModelId == "qwen3-embedding-0.6b")
        viewer.remove.errors.includes("ML_MODEL_ADMIN") && viewer.add.errors.includes("ML_MODEL_ADMIN")
        admin.page.mayManage == true
        admin.remove.errors.includes("in no model catalog and was not added from disk")
        admin.add.errors.includes("not inside ml@models-location or ml@model-roots")
        row == null
    }
})

feature("A catalog model's files location is ML_MODEL_ADMIN's, refused outside what the helper may read, and cleared", {
    when() {
        const id = "qwen3-embedding-0.6b", dir = "runtime://models/spec-own-files"
        const findRow = () => ec.entity.find("moqui.llm.LlmLocalModel").condition("localModelId", id).useCache(false)
            .disableAuthz().one()
        const before = findRow()
        const runtime = String(ec.factory.getRuntimePath())
        ec.resource.getLocationReference(dir + "/notes.txt").putText("the owner's")
        const own = runtime + "/models/spec-own-files"
        const store = (filesLocation) => call("store#LocalModelFilesLocation", {localModelId: id, filesLocation})
        const viewer = asUser(VIEWER_NAME, () => store(own))
        const filesText = (page) =>
            (Array.from(page.catalogList || []).find(model => model.localModelId == id) || {}).filesText
        const admin = asUser(ADMIN_NAME, () => {
            const refused = {system: store("/etc"), runtime: store(runtime), relative: store("models/spec-own-files")}
            const set = store(own)
            const setRow = findRow()
            const setText = filesText(call("get#BuiltInModels", {}))
            const readOnly = call("store#LocalModelFilesLocation", {localModelId: id, filesLocation: own, filesInPlace: "Y"})
            const blocked = call("download#LocalModel", {localModelId: id})
            const detached = call("remove#LocalModel", {localModelId: id})
            const cleared = store("")
            return {refused, set, readOnly, blocked, detached, setLocation: setRow ? setRow.filesLocation : null, setText, cleared,
                clearedRow: findRow(), clearedText: filesText(call("get#BuiltInModels", {}))}
        })
        ec.artifactExecution.disableAuthz()
        try {
            if (!before) ec.entity.find("moqui.llm.LlmLocalModel").condition("localModelId", id).deleteAll()
            ec.resource.getLocationReference(dir + "/notes.txt").delete()
            ec.resource.getLocationReference(dir).delete()
        } finally { ec.artifactExecution.enableAuthz() }
        return {viewer, admin}
    },
    then({viewer, admin}) {
        viewer.errors.includes("ML_MODEL_ADMIN")
        // named as resolved (macOS's /etc is /private/etc)
        /system's (\/private)?\/etc/.test(admin.refused.system.errors)
        admin.refused.runtime.errors.includes("runtime directory")
        admin.refused.relative.errors.includes("not an absolute path")
        admin.set.errors == "" && String(admin.set.filesLocation).endsWith("/models/spec-own-files")
        String(admin.setLocation).endsWith("/models/spec-own-files")
        String(admin.setText).includes("spec-own-files (its own location)")
        admin.readOnly.errors == "" && String(admin.readOnly.filesText).includes("read-only")
        admin.blocked.errors.includes("read-only")
        admin.detached.errors == "" && admin.detached.removedText.includes("Detached")
        admin.cleared.errors == "" && admin.clearedRow != null && admin.clearedRow.filesLocation == null
        String(admin.clearedText).endsWith("(the store)")
    }
})

feature("A catalog model's offered settings are set one at a time, refused outside their range or choices, and cleared", {
    when() {
        const findRow = () => ec.entity.find("moqui.llm.LlmLocalModel").condition("localModelId", QWEN4).useCache(false)
            .disableAuthz().one()
        const before = findRow()
        const set = (settingName, value) => call("store#LocalModelSetting", {localModelId: QWEN4, settingName, value})
        const result = asUser(VIEWER_NAME, () => {
            const contexts = set("contexts", "2")
            const kv = set("kv_cache", "fp8")
            const setJson = (findRow() || {}).settingsJson
            const refused = {range: set("contexts", "99"), choice: set("kv_cache", "bf16"), whole: set("contexts", "1.5"),
                unknown: set("no_such_setting", "1"),
                json: call("store#LocalModelSettings", {localModelId: QWEN4, settingsJson: '{"contexts": 0}'})}
            const keptJson = (findRow() || {}).settingsJson
            const shown = call("get#LocalModelSetup", {localModelId: QWEN4, settingName: "contexts"})
            const cleared = [set("contexts", ""), set("kv_cache", "")]
            return {contexts, kv, setJson, refused, keptJson, shown, cleared, clearedRow: findRow()}
        })
        ec.artifactExecution.disableAuthz()
        try { if (!before) ec.entity.find("moqui.llm.LlmLocalModel").condition("localModelId", QWEN4).deleteAll() } finally { ec.artifactExecution.enableAuthz() }
        return result
    },
    then({contexts, kv, setJson, refused, keptJson, shown, cleared, clearedRow}) {
        contexts.errors == "" && contexts.valueText == "2" && kv.errors == ""
        JSON.parse(setJson).contexts == 2 && JSON.parse(setJson).kv_cache == "fp8"
        refused.range.errors.includes("contexts 99 is not 1 to 16")
        refused.choice.errors.includes("is not one of auto, f32, f16 or fp8")
        refused.whole.errors.includes("contexts 1.5 is not 1 to 16")
        refused.unknown.errors.includes("offers no setting no_such_setting")
        refused.json.errors.includes("contexts 0 is not 1 to 16")
        keptJson == setJson
        Array.from(shown.settingList).length == 1 && shown.settingList[0].valueText == "2" && shown.settingList[0].sourceText == "Set here"
        cleared.every(out => out.errors == "" && out.valueText == "cleared")
        clearedRow == null || clearedRow.settingsJson == null
    }
})

feature("The Set up page shows where the model would load or why not yet, and the GPU helper it wants", {
    when() {
        const setup = asUser(VIEWER_NAME, () => call("get#LocalModelSetup", {localModelId: QWEN4}))
        // a helper that said hello with a CUDA GPU wants nothing named (a GPU this build uses, NVIDIA's)
        const built = asUser(VIEWER_NAME, () => call("get#BuiltInModels", {}))
        const cudaHere = Array.from((built.hardware || {}).gpuList || []).some(gpu => gpu.usedText == "Used by this build" && gpu.vendor == "Nvidia")
        // the three setup services refuse a user without AgentAdmin, with the same parameters that pass for one
        const nobody = asUser(NOBODY_NAME, () => ({
            get: call("get#LocalModelSetup", {localModelId: QWEN4}),
            store: call("store#LocalModelSetting", {localModelId: QWEN4, settingName: "contexts", value: ""}),
            make: call("create#LocalModelAgentModel", {localModelId: SMALL_CHAT}),
        }))
        const test = ec.screen.makeTest().rootScreen(systemRoot).renderMode("qvt").withStaticData()
        const page = test.render("Llm/Models/BuiltInModel", {localModelId: QWEN4, lastStandalone: "true"}, null)
        const errors = Array.from(page.errorMessages || []).join(" | ")
        ec.message.clearErrors()
        return {setup, cudaHere, nobody, errors, output: String(page.output || "")}
    },
    then({setup, cudaHere, nobody, errors, output}) {
        setup.errors == "" && setup.placesItself == true
        Array.from(setup.variantList || []).length == 4
        String(setup.comparisonText).includes("tokens") && String(setup.activeText).length > 0
        output.includes("Compare variants")
        // the plan's answer (a helper running with the files here), else why it has none yet
        Array.from(setup.planList || []).length > 0 || String(setup.planNote).length > 0
        String(setup.helperText).includes("moqui-ml-helper-cuda") || (cudaHere && setup.helperText == null)
        nobody.get.errors.includes("AgentAdmin") && nobody.get.settingList == null
        nobody.store.errors.includes("AgentAdmin") && nobody.make.errors.includes("AgentAdmin")
        setup.mode == "chat" && setup.canMakeAgent == false
        errors == ""
        !output.includes("Error rendering") && !output.includes("Exception in render")
        output.includes("Where it would load") && output.includes("Its settings") && output.includes("Contexts on the GPUs")
        output.includes("applies at its next load")
    }
})

feature("A model for agents is made from a catalog chat model, and refused when one names it", {
    when() {
        const models = () => ec.entity.find("moqui.llm.LlmModel").condition("providerModel", SMALL_CHAT).useCache(false)
            .disableAuthz().list()
        const before = Array.from(models()).length
        const result = asUser(VIEWER_NAME, () => ({
            made: call("create#LocalModelAgentModel", {localModelId: SMALL_CHAT}),
            again: call("create#LocalModelAgentModel", {localModelId: SMALL_CHAT}),
            notChat: call("create#LocalModelAgentModel", {localModelId: "qwen3-embedding-0.6b"}),
        }))
        const row = result.made.modelId ? ec.entity.find("moqui.llm.LlmModel").condition("modelId", result.made.modelId)
            .useCache(false).disableAuthz().one() : null
        ec.artifactExecution.disableAuthz()
        try { if (row) ec.entity.find("moqui.llm.LlmModel").condition("modelId", row.modelId).deleteAll() } finally { ec.artifactExecution.enableAuthz() }
        return Object.assign(result, {before, row})
    },
    then({before, made, again, notChat, row}) {
        before == 0
        made.errors == "" && made.modelId == SMALL_CHAT
        row != null && row.llmEndpointId != null && row.providerModel == SMALL_CHAT
        row.tier == "fast" && row.contextWindow == 8192 && row.maxOutput == 2048
        JSON.parse(row.reasoningJson).none.enable_thinking == false
        again.errors.includes("names " + SMALL_CHAT + " already")
        notChat.errors.includes("is not a chat model")
    }
})
