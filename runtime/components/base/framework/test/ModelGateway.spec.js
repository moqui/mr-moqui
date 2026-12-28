// Real-boundary and service-contract spec for org.moqui.llm.ModelGatewayServices (ModelGateway.js).
// When MOQUI_LLM_GATEWAY_BASE_URL is set, calls go directly over loopback HTTP to the local /llm/v1 server.
// When unset (standalone ./moq test framework --spec ModelGateway), HttpFixtures provides the HTTP transport.
spec({
    database: false,
    setupSpec() {
        ec.resource.script("component://framework/service/org/moqui/llm/ModelGateway.js").execute("clearCache", {})
    },
    cleanupSpec() {
        ec.resource.script("component://framework/service/org/moqui/llm/ModelGateway.js").execute("clearCache", {})
        try {
            const http = ec.factory.getTool("HttpFixtures")
            if (http) http.reset()
        } catch (e) { /* ignore */ }
    }
})

const SVC = "org.moqui.llm.ModelGatewayServices."
function envOrProp(name) {
    try {
        if (typeof System !== "undefined" && System && typeof System.getProperty === "function") {
            const v = System.getProperty(name)
            if (v != null && String(v).trim() !== "") return String(v).trim()
        }
    } catch (e) { /* ignore */ }
    return ""
}

const LIVE_URL = envOrProp("MOQUI_LLM_GATEWAY_BASE_URL")
const LIVE_UNREACHABLE_URL = envOrProp("MOQUI_LLM_GATEWAY_UNREACHABLE_URL") || "http://127.0.0.1:1/llm/v1"
const LIVE_KEY = envOrProp("MOQUI_LLM_GATEWAY_API_KEY") || "test-gateway-key"

function invoke(op, params) {
    const out = ec.service.sync().name(SVC + op).parameters(params || {}).disableAuthz().call() || {}
    const error = ec.message.hasError() ? ec.message.getErrorsString() : ""
    ec.message.clearErrors()
    return Object.assign({}, out, {error})
}

function liveStats() {
    if (!LIVE_URL) return null
    const statsUrl = LIVE_URL.replace(/\/llm\/v1\/?$/, "") + "/__stats"
    const resp = ec.service.rest().method("GET").uri(statsUrl).allowInternal().timeout(5).call()
    return JSON.parse(String(resp.text() || "{}"))
}

const FIXTURE_BASE = "https://gateway.spec.example/llm/v1"
const FIXTURE_UNREACHABLE = "https://unreachable.spec.example/llm/v1"
let fixturesReady = false
function ensureFixtures() {
    if (LIVE_URL || fixturesReady) return
    const http = ec.factory.getTool("HttpFixtures")
    http.enable()
    http.add({
        method: "GET",
        url: FIXTURE_BASE + "/models",
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({
            object: "list",
            data: [
                {id: "fast-classifier", object: "model"},
                {id: "structured-scorer", object: "model"},
                {id: "bad-schema-model", object: "model"}
            ]
        })
    })
    http.add({
        method: "GET",
        url: FIXTURE_UNREACHABLE + "/models",
        status: 503,
        contentType: "application/json",
        body: JSON.stringify({error: {message: "gateway unavailable", code: "service_unavailable"}})
    })
    http.add({
        method: "POST",
        url: FIXTURE_BASE + "/chat/completions",
        bodyContains: "\"model\":\"structured-scorer\"",
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({
            id: "chatcmpl-spec-1",
            object: "chat.completion",
            model: "structured-scorer",
            choices: [{index: 0, message: {role: "assistant", content: JSON.stringify({score: 9, label: "fit", reasons: ["clear match"]})}, finish_reason: "stop"}],
            usage: {prompt_tokens: 42, completion_tokens: 18, total_tokens: 60}
        })
    })
    http.add({
        method: "POST",
        url: FIXTURE_BASE + "/chat/completions",
        bodyContains: "\"model\":\"bad-schema-model\"",
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({
            id: "chatcmpl-spec-bad",
            object: "chat.completion",
            model: "bad-schema-model",
            choices: [{index: 0, message: {role: "assistant", content: JSON.stringify({score: "not-a-number"})}, finish_reason: "stop"}],
            usage: {prompt_tokens: 20, completion_tokens: 8, total_tokens: 28}
        })
    })
    http.add({
        method: "POST",
        url: FIXTURE_BASE + "/chat/completions",
        bodyContains: "\"model\":\"missing-alias\"",
        status: 404,
        contentType: "application/json",
        body: JSON.stringify({error: {message: "Unknown model alias missing-alias", type: "invalid_request_error", code: "model_not_found"}})
    })
    fixturesReady = true
}

const BASE = () => { ensureFixtures(); return LIVE_URL || FIXTURE_BASE }
const UNREACHABLE = () => { ensureFixtures(); return LIVE_URL ? LIVE_UNREACHABLE_URL : FIXTURE_UNREACHABLE }

feature("check#ModelReadiness lists configured aliases and reports ready true when all required aliases exist", {
    when() {
        return invoke("check#ModelReadiness", {
            requiredAliases: ["fast-classifier", "structured-scorer"],
            gatewayBaseUrl: BASE(),
            apiKey: LIVE_KEY
        })
    },
    then(out) {
        out.error === ""
        out.ready === true
        Array.from(out.availableAliases).includes("fast-classifier")
        Array.from(out.availableAliases).includes("structured-scorer")
        Array.from(out.missingAliases).length === 0
        Array.from(out.warnings).length === 0
    }
})

feature("check#ModelReadiness returns ready false and loud MODEL_ALIAS_UNBOUND warning when an alias is missing", {
    when() {
        return invoke("check#ModelReadiness", {
            requiredAliases: ["fast-classifier", "unbound-alias"],
            gatewayBaseUrl: BASE(),
            apiKey: LIVE_KEY
        })
    },
    then(out) {
        out.error === ""
        out.ready === false
        Array.from(out.missingAliases).join(",") === "unbound-alias"
        Array.from(out.warnings).length === 1
        out.warnings[0].code === "MODEL_ALIAS_UNBOUND"
        out.warnings[0].state === "warning"
        out.warnings[0].alias === "unbound-alias"
        out.warnings[0].fixRoute === "llmGateway"
        /unbound-alias/.test(String(out.warnings[0].message))
    }
})

feature("check#ModelReadiness returns ready false and loud MODEL_UNAVAILABLE warning when gateway is unreachable", {
    when() {
        return invoke("check#ModelReadiness", {
            requiredAliases: ["fast-classifier"],
            gatewayBaseUrl: UNREACHABLE(),
            apiKey: LIVE_KEY,
            timeoutMs: 2000
        })
    },
    then(out) {
        out.error === ""
        out.ready === false
        Array.from(out.missingAliases).join(",") === "fast-classifier"
        Array.from(out.warnings).length >= 1
        out.warnings[0].code === "MODEL_UNAVAILABLE"
        out.warnings[0].fixRoute === "llmGateway"
        String(out.warnings[0].message).length > 10
    }
})

feature("call#Model validates responseSchema and enforces one-run-per-key idempotency with 1 HTTP call for 2 invocations", {
    when() {
        invoke("clear#ModelGatewayCache", {})
        const schema = {
            type: "object",
            required: ["score", "label"],
            properties: {
                score: {type: "number", minimum: 0, maximum: 10},
                label: {type: "string", enum: ["fit", "noise"]},
                reasons: {type: "array", items: {type: "string"}}
            },
            additionalProperties: false
        }
        const before = liveStats()
        const first = invoke("call#Model", {
            alias: "structured-scorer",
            messages: [{role: "user", content: "Score item 1"}],
            responseSchema: schema,
            idempotencyKey: "spec-idem-key-1",
            gatewayBaseUrl: BASE(),
            apiKey: LIVE_KEY
        })
        const afterFirst = liveStats()
        const second = invoke("call#Model", {
            alias: "structured-scorer",
            messages: [{role: "user", content: "Score item 1"}],
            responseSchema: schema,
            idempotencyKey: "spec-idem-key-1",
            gatewayBaseUrl: BASE(),
            apiKey: LIVE_KEY
        })
        const afterSecond = liveStats()
        // the key again, for something else
        const other = invoke("call#Model", {
            alias: "structured-scorer",
            messages: [{role: "user", content: "Score item 2"}],
            idempotencyKey: "spec-idem-key-1",
            gatewayBaseUrl: BASE(),
            apiKey: LIVE_KEY
        })
        return {first, second, other, before, afterFirst, afterSecond}
    },
    then({first, second, other, before, afterFirst, afterSecond}) {
        /MODEL_INVALID_REQUEST/.test(other.error) && !other.content
        first.error === "" && second.error === ""
        first.cached === false && second.cached === true
        first.parsed.score === 9 && first.parsed.label === "fit"
        second.parsed.score === 9 && second.parsed.label === "fit"
        first.usage.total_tokens === 60
        !LIVE_URL || ((afterFirst.chatCalls - before.chatCalls) === 1 && (afterSecond.chatCalls - before.chatCalls) === 1)
    }
})

feature("call#Model asks the conf's gateway when the call names none, and says so when there is none", {
    when() {
        const ask = () => invoke("call#Model", {alias: "structured-scorer", messages: [{role: "user", content: "Score item 3"}], apiKey: LIVE_KEY})
        const none = ask()
        return {none, configured: withConf("llm-facade/gateway@client-url", BASE(), ask)}
    },
    then({none, configured}) {
        /MODEL_INVALID_REQUEST.*client-url/.test(none.error)
        configured.error === "" && configured.parsed.score === 9
    }
})

feature("call#Model is refused with a transaction open", {
    when() {
        let out = null
        // its own transaction, which the refusal marks to be rolled back
        const began = ec.transaction.begin(30)
        try {
            out = invoke("call#Model", {alias: "structured-scorer", messages: [{role: "user", content: "Score item 4"}], gatewayBaseUrl: BASE(), apiKey: LIVE_KEY})
        } finally {
            ec.transaction.rollback(began, "end of the check", null)
        }
        return out
    },
    then(out) {
        /MODEL_INVALID_REQUEST.*transaction/.test(out.error)
    }
})

feature("call#Model fails loudly with MODEL_SCHEMA_MISMATCH on malformed schema responses", {
    when() {
        const schema = {
            type: "object",
            required: ["score", "label"],
            properties: {
                score: {type: "number"},
                label: {type: "string"}
            },
            additionalProperties: false
        }
        return invoke("call#Model", {
            alias: "bad-schema-model",
            messages: [{role: "user", content: "Trigger schema mismatch"}],
            responseSchema: schema,
            gatewayBaseUrl: BASE(),
            apiKey: LIVE_KEY
        })
    },
    then(out) {
        /MODEL_SCHEMA_MISMATCH/.test(String(out.error))
    }
})

feature("call#Model fails loudly with MODEL_ALIAS_UNBOUND on 404 model_not_found", {
    when() {
        return invoke("call#Model", {
            alias: "missing-alias",
            messages: [{role: "user", content: "Ping missing alias"}],
            gatewayBaseUrl: BASE(),
            apiKey: LIVE_KEY
        })
    },
    then(out) {
        /MODEL_ALIAS_UNBOUND/.test(String(out.error))
    }
})

feature("call#Model fails loudly with MODEL_UNAVAILABLE when gateway is unreachable", {
    when() {
        return invoke("call#Model", {
            alias: "structured-scorer",
            messages: [{role: "user", content: "Ping unreachable gateway"}],
            gatewayBaseUrl: UNREACHABLE(),
            apiKey: LIVE_KEY,
            timeoutMs: 2000
        })
    },
    then(out) {
        /MODEL_UNAVAILABLE/.test(String(out.error))
    }
})
