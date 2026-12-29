// org.moqui.llm.ModelGatewayServices (ModelGateway.js): one answer of a model by alias for a server script, made with ec.llm for
// the user who calls. The model is the fake of the built-in engine, which answers a schema with a sample of it; that a guarded
// account gets none is in GuardedAccount.spec.js, and ec.llm's own rules are in crates/moqui-llm.
// Run: ./moq test framework --spec ModelGateway
const P = "GATEWAY_SPEC_"
const CAROL = P + "CAROL"
const BOB = P + "BOB"
const MODEL = "gateway-spec-model"
const ALIAS = "gateway-spec"
const THINKER = "gateway-spec-thinker"
const FEATURE = "gateway-spec-feature"
const SVC = "org.moqui.llm.ModelGatewayServices."
const SCORE = {
    type: "object",
    required: ["score", "label"],
    properties: {
        score: {type: "number", minimum: 0, maximum: 10},
        label: {type: "string", enum: ["fit", "noise"]}
    },
    additionalProperties: false
}

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
const make = (entityName, fields) => sys(() => ec.entity.makeValue(entityName).setAll(fields).create())
const remove = (entityName, field, ids) => sys(() => ec.entity.find(entityName).condition(field, "in", ids).deleteAll())
const callOf = out => sys(() => ec.entity.find("moqui.llm.LlmCall").condition({callId: out.callIds[0]}).one())
const callsOf = userId => sys(() => ec.entity.find("moqui.llm.LlmCall").condition({userId, modelId: MODEL}).count())
const username = userId => userId.toLowerCase().replace(/_/g, ".")
function invoke(op, params, userId = CAROL) {
    ec.user.internalLoginUser(username(userId))
    const out =
        ec.service
            .sync()
            .name(SVC + op)
            .parameters(params || {})
            .disableAuthz()
            .call() || {}
    const error = ec.message.hasError() ? ec.message.getErrorsString() : ""
    ec.message.clearErrors()
    return Object.assign({}, out, {error})
}
const user = content => [{role: "user", content}]
const ask = (params, userId) =>
    invoke("call#Model", Object.assign({alias: ALIAS, messages: user("Score item 1")}, params), userId)

const says = (out, ...words) => words.every(word => out.error.includes(word))

function clean() {
    remove("moqui.llm.LlmQuota", "quotaId", [P + "QUOTA"])
    remove("moqui.llm.LlmModelAlias", "alias", [ALIAS, THINKER, FEATURE])
    remove("moqui.llm.LlmFeatureBinding", "featureId", [FEATURE])
    remove("moqui.llm.LlmModel", "modelId", [MODEL, THINKER])
    remove("moqui.llm.LlmCall", "userId", [CAROL, BOB])
}

spec({
    requires: ["llm"],
    setupSpec() {
        for (const userId of [CAROL, BOB])
            if (!sys(() => ec.entity.find("moqui.security.UserAccount").condition({userId}).one()))
                make("moqui.security.UserAccount", {
                    userId,
                    username: username(userId),
                    userFullName: "Gateway spec",
                    disabled: "N"
                })
        clean()
        make("moqui.llm.LlmModel", {modelId: MODEL, llmEndpointId: "local", providerModel: "fake:chat"})
        make("moqui.llm.LlmModelAlias", {alias: ALIAS, modelId: MODEL})
    },
    cleanupSpec() {
        invoke("clear#ModelGatewayCache", {})
        clean()
        ec.user.internalLoginUser("john.doe")
    }
})

feature("call#Model answers for the user who calls, whose call is in the log, with the gateway itself off", {
    when() {
        const system = {role: "system", content: "Be short"}
        const parts = {
            role: "user",
            content: [
                {type: "text", text: "Hello"},
                {type: "text", text: "there"}
            ]
        }
        const out = ask({messages: [system, parts], maxTokens: 500})
        const cut = ask({maxTokens: 1})
        return {out, row: callOf(out), cut}
    },
    then({out, row, cut}) {
        ec.factory.getConfValue("llm-facade/gateway@enabled") !== "true"
        out.error === ""
        out.model === MODEL
        // the system's words are no turn of the user's
        out.content === "Fake local reply to: Hello\nthere"
        out.parsed == null
        out.finish === "stop"
        out.usage.inputTokens > 0 && out.usage.outputTokens > 0
        row.userId === CAROL
        cut.finish === "length"
    }
})

feature("call#Model takes a reasoning level, else has the feature's, and low for a model", {
    when() {
        // a model that reasons at low, as its settings say
        make("moqui.llm.LlmModel", {
            modelId: THINKER,
            llmEndpointId: "local",
            providerModel: "fake:chat",
            apiConfigJson: JSON.stringify({think: true}),
            reasoningJson: JSON.stringify({low: {enable_thinking: true}})
        })
        make("moqui.llm.LlmFeatureBinding", {featureId: FEATURE, modelId: THINKER, reasoningLevel: "none"})
        make("moqui.llm.LlmModelAlias", {alias: THINKER, modelId: THINKER})
        make("moqui.llm.LlmModelAlias", {alias: FEATURE, featureId: FEATURE})
        const reasoned = params => {
            const out = ask(params)
            return out.error || callOf(out).reasoningTokens > 0
        }
        return {
            model: reasoned({alias: THINKER}),
            modelNone: reasoned({alias: THINKER, reasoning: "none"}),
            feature: reasoned({alias: FEATURE}),
            featureLow: reasoned({alias: FEATURE, reasoning: "low"}),
            unknown: ask({reasoning: "a lot"})
        }
    },
    then({model, modelNone, feature, featureLow, unknown}) {
        model === true
        modelNone === false
        feature === false
        featureLow === true
        says(unknown, "MODEL_INVALID_REQUEST", "reasoning", "medium")
    }
})

feature("call#Model checks the answer against the schema, and keeps it for the key, the user and the request", {
    when() {
        invoke("clear#ModelGatewayCache", {})
        const keyed = {responseSchema: SCORE, idempotencyKey: "spec-key"}
        const before = callsOf(CAROL)
        const first = ask(keyed)
        const second = ask(keyed)
        const made = callsOf(CAROL) - before
        const other = ask(Object.assign({}, keyed, {messages: user("Score item 2")}))
        const bobs = ask(keyed, BOB)
        invoke("clear#ModelGatewayCache", {alias: ALIAS, idempotencyKey: "spec-key"})
        return {first, second, made, other, bobs, cleared: ask(keyed)}
    },
    then({first, second, made, other, bobs, cleared}) {
        first.error === "" && second.error === ""
        first.cached === false && second.cached === true
        first.parsed.score === 1 && first.parsed.label === "fit"
        second.parsed.score === 1 && second.callIds[0] === first.callIds[0]
        made === 1
        says(other, "MODEL_INVALID_REQUEST", "idempotencyKey")
        !other.content
        // another user's key is another
        bobs.cached === false && bobs.error === ""
        cleared.cached === false
    }
})

feature("call#Model says with a code why there is no answer", {
    when() {
        const failing = {
            unbound: ask({alias: "gateway-spec-nobody"}),
            // the fake's sample has no label, and is asked for again once
            mismatch: ask({responseSchema: {type: "object", required: ["label"], properties: {score: {type: "number"}}}}),
            bound: ask({
                responseSchema: {type: "object", properties: {list: {type: "array", items: {type: "number", minimum: 5}}}}
            }),
            picture: ask({
                messages: [{role: "user", content: [{type: "image_url", image_url: {url: "data:image/png;base64,AA=="}}]}]
            }),
            tool: ask({messages: [{role: "tool", content: "3"}]}),
            none: ask({
                messages: [
                    {role: "system", content: "Be short"},
                    {role: "assistant", content: "Hello"}
                ]
            })
        }
        make("moqui.llm.LlmQuota", {quotaId: P + "QUOTA", userId: BOB, maxTokens: 1})
        failing.quota = ask({}, BOB)
        // its own transaction, which the refusal marks to be rolled back
        const began = ec.transaction.begin(30)
        try {
            failing.transaction = ask({})
        } finally {
            ec.transaction.rollback(began, "end of the check", null)
        }
        return failing
    },
    then({unbound, mismatch, bound, picture, tool, none, quota, transaction}) {
        says(unbound, "MODEL_ALIAS_UNBOUND", "gateway-spec-nobody")
        says(mismatch, "MODEL_SCHEMA_MISMATCH", "label")
        says(bound, "MODEL_SCHEMA_MISMATCH", "list[0]", "minimum")
        says(picture, "MODEL_INVALID_REQUEST", "text")
        says(tool, "MODEL_INVALID_REQUEST", "role")
        says(none, "MODEL_INVALID_REQUEST", "user")
        says(quota, "MODEL_UNAVAILABLE", "refused")
        says(transaction, "MODEL_INVALID_REQUEST", "transaction")
    }
})

feature("check#ModelReadiness names each alias that has no model, and sends nothing", {
    when() {
        const before = callsOf(CAROL)
        const ready = invoke("check#ModelReadiness", {requiredAliases: [ALIAS]})
        const missing = invoke("check#ModelReadiness", {requiredAliases: [ALIAS, "gateway-spec-nobody"]})
        return {ready, missing, made: callsOf(CAROL) - before}
    },
    then({ready, missing, made}) {
        ready.ready === true && Array.from(ready.warnings).length === 0
        missing.ready === false
        Array.from(missing.availableAliases).join() === ALIAS
        Array.from(missing.missingAliases).join() === "gateway-spec-nobody"
        missing.warnings[0].code === "MODEL_ALIAS_UNBOUND" && missing.warnings[0].alias === "gateway-spec-nobody"
        made === 0
    }
})
