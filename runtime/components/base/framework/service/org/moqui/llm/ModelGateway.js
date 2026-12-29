// One answer of a model for a server script, by alias (org.moqui.llm.ModelGatewayServices; docs/ai/Gateway.md): ec.llm
// makes the call, for the current user, and this adds the codes of its failures, the answer kept for an idempotency key, the
// chat message shape of OpenAI's API and the check of the aliases an app needs.

const CACHE_NAME = "llm.gateway.idempotency"
const DEFAULT_TIMEOUT_MS = 60000
// as ec.llm has them (crates/moqui-llm/src/conf.rs ReasoningLevel)
const REASONING_LEVELS = ["none", "low", "medium", "high", "max"]

function codedError(code, message) {
    const err = new Error(code + ": " + message)
    err.code = code
    return err
}
const invalid = message => codedError("MODEL_INVALID_REQUEST", message)
const textOf = value => (value == null ? "" : String(value).trim())
const messageOf = err => String((err && err.message) || err)
const plain = value => (value == null ? null : JSON.parse(JSON.stringify(value)))

const isOn = () => ec.factory.hasFeature("llm") && ec.llm.isEnabled()

// Whether no model works for the current user. ec.llm asks it too; here it comes before a kept answer.
function modelsRefused() {
    const out = ec.service.sync().name("org.moqui.llm.ModelGatewayServices.get#ModelsRefused").disableAuthz().call()
    return !out || out.refused !== false
}

// The answers of an idempotency key are each user's own.
const cacheKeyOf = (alias, idempotencyKey) => JSON.stringify([textOf(ec.user.userId), alias, idempotencyKey])

// The text of a message: a string, or a list of text parts. ec.llm sends nothing else.
function contentOf(message) {
    const parts = Array.isArray(message.content) ? message.content : [{type: "text", text: message.content}]
    if (!parts.every(part => part && part.type === "text" && typeof part.text === "string"))
        throw invalid("the content of a message is text, or a list of text parts")
    return parts.map(part => part.text).join("\n")
}

// OpenAI's chat messages as ec.llm takes them: the system's apart from the turns.
function conversationOf(messages) {
    const system = []
    const turns = []
    for (const message of messages) {
        const role = textOf(message && message.role)
        const isSystem = role === "system" || role === "developer"
        if (!isSystem && role !== "user" && role !== "assistant")
            throw invalid("a message is of the role system, developer, user or assistant, not '" + role + "'")
        const text = contentOf(message)
        if (!text.trim()) throw invalid("a message has no text")
        if (isSystem) system.push(text)
        else turns.push({role, text})
    }
    if (!turns.some(turn => turn.role === "user")) throw invalid("messages must have one of the user")
    return {system: system.join("\n\n"), messages: turns}
}

// The first bound of a schema that a value breaks, or null. ec.llm checks the types, enums and required properties.
function brokenBound(value, schema, path = "$") {
    if (!schema || typeof schema !== "object" || value == null) return null
    const isText = typeof value === "string"
    const size =
        typeof value === "number" ? value : isText ? Array.from(value).length : Array.isArray(value) ? value.length : null
    if (size != null) {
        const [least, most] = isText
            ? ["minLength", "maxLength"]
            : Array.isArray(value)
              ? ["minItems", "maxItems"]
              : ["minimum", "maximum"]
        if (typeof schema[least] === "number" && size < schema[least])
            return path + " is under its " + least + " " + schema[least]
        if (typeof schema[most] === "number" && size > schema[most]) return path + " is over its " + most + " " + schema[most]
    }
    if (typeof value !== "object") return null
    const inside = Array.isArray(value)
        ? value.map((item, index) => [item, schema.items, path + "[" + index + "]"])
        : Object.entries(schema.properties || {}).map(([name, property]) => [value[name], property, path + "." + name])
    for (const [item, itemSchema, itemPath] of inside) {
        const broken = brokenBound(item, itemSchema, itemPath)
        if (broken) return broken
    }
    return null
}

// Why no call to an alias can be made now, or null. Nothing is sent.
function unboundReason(alias) {
    try {
        ec.llm.estimate({alias})
        return null
    } catch (err) {
        return messageOf(err)
    }
}

function complete(alias, options) {
    if (!isOn()) throw codedError("MODEL_UNAVAILABLE", "Model calls are not on in this server (llm-facade)")
    const unbound = unboundReason(alias)
    if (unbound) throw codedError("MODEL_ALIAS_UNBOUND", "Alias '" + alias + "' has no model that can take a call: " + unbound)
    let answer
    try {
        answer = ec.llm.complete(Object.assign({alias}, options))
    } catch (err) {
        const why = messageOf(err)
        // the words of ec.llm's own errors (crates/moqui-llm/src/lib.rs run_complete)
        const code = /does not follow the schema/.test(why) ? "MODEL_SCHEMA_MISMATCH" : "MODEL_UNAVAILABLE"
        throw codedError(code, "The call of alias '" + alias + "' failed: " + why)
    }
    const broken = brokenBound(answer.json, options.schema)
    if (broken)
        throw codedError("MODEL_SCHEMA_MISMATCH", "The answer of alias '" + alias + "' does not follow the schema: " + broken)
    return answer
}

function callModel(params) {
    if (modelsRefused()) throw codedError("MODEL_REFUSED", "The models are not available to this user")
    if (ec.transaction.isTransactionInPlace())
        throw invalid("a model is called outside a transaction, whose locks would wait for the answer")
    const alias = textOf(params.alias)
    if (!alias) throw invalid("alias is required")
    const request = conversationOf(Array.from(params.messages || []).map(plain))
    if (params.responseSchema) request.schema = plain(params.responseSchema)
    if (params.maxTokens != null && params.maxTokens !== "") request.maxOutput = Number(params.maxTokens)
    const reasoning = textOf(params.reasoning)
    if (reasoning) {
        if (!REASONING_LEVELS.includes(reasoning))
            throw invalid("reasoning is one of " + REASONING_LEVELS.join(", ") + ", not '" + reasoning + "'")
        request.reasoning = reasoning
    }

    // the answer kept for the key, when it is the answer of this request
    const store = ec.cache.getCache(CACHE_NAME)
    const idempotencyKey = textOf(params.idempotencyKey) || null
    const cacheKey = idempotencyKey ? cacheKeyOf(alias, idempotencyKey) : null
    const digest = cacheKey ? ec.resource.digestText(JSON.stringify(request)) : null
    const hit = cacheKey ? store.get(cacheKey) : null
    if (hit) {
        const kept = JSON.parse(hit)
        if (kept.digest !== digest) throw invalid("idempotencyKey was used for another request of alias '" + alias + "'")
        return Object.assign({}, kept.result, {cached: true})
    }

    const timeoutSeconds = Math.max(1, Math.ceil((Number(params.timeoutMs) || DEFAULT_TIMEOUT_MS) / 1000))
    const answer = complete(alias, Object.assign({timeoutSeconds}, request))
    const result = {
        alias,
        model: answer.modelId,
        content: answer.text,
        parsed: plain(answer.json),
        finish: answer.finish,
        usage: {
            inputTokens: answer.inputTokens,
            cachedInputTokens: answer.cachedInputTokens,
            outputTokens: answer.outputTokens,
            cost: answer.cost == null ? null : toNumber(answer.cost)
        },
        callIds: Array.from(answer.callIds),
        cached: false,
        idempotencyKey
    }
    if (cacheKey) store.put(cacheKey, JSON.stringify({digest, result}))
    return result
}

function checkReadiness(params) {
    const required = Array.from(params.requiredAliases || [])
        .map(textOf)
        .filter(Boolean)
    const warning = (state, code, alias, subject, message) => ({state, code, alias, subject, message, fixRoute: "llmGateway"})
    let missingAliases = required
    let warnings = []
    if (isOn()) {
        const reasons = new Map(required.map(alias => [alias, unboundReason(alias)]))
        missingAliases = required.filter(alias => reasons.get(alias))
        warnings = missingAliases.map(alias =>
            warning(
                "warning",
                "MODEL_ALIAS_UNBOUND",
                alias,
                "llm-alias:" + alias,
                "The model alias '" +
                    alias +
                    "' has no model that can take a call: " +
                    reasons.get(alias) +
                    ". Bind it in System > LLM > Gateway or in llm-facade."
            )
        )
    } else {
        warnings = [
            warning(
                "unavailable",
                "MODEL_UNAVAILABLE",
                null,
                "llm",
                "Model calls are not on in this server (llm-facade), so these aliases cannot answer: " + required.join(", ")
            )
        ]
    }
    for (const one of warnings) ec.logger.warn("Model readiness: " + one.message)
    return {
        ready: !warnings.length,
        availableAliases: required.filter(alias => !missingAliases.includes(alias)),
        missingAliases,
        warnings
    }
}

function clearCache(params) {
    const store = ec.cache.getCache(CACHE_NAME)
    const [alias, idempotencyKey] = [textOf(params.alias), textOf(params.idempotencyKey)]
    if (alias && idempotencyKey) store.remove(cacheKeyOf(alias, idempotencyKey))
    else store.clear()
    return {cleared: true}
}

const api = {
    execute(op, params) {
        const ops = {callModel, checkReadiness, clearCache}
        if (!ops[op]) throw new Error("Unknown ModelGateway operation: " + op)
        return ops[op](params || {})
    }
}
api
