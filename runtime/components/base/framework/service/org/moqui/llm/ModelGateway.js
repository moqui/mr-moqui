// Shared single-shot model gateway client over /llm/v1 (org.moqui.llm.ModelGatewayServices).
// Keeps one-run-per-key idempotency, validates JSON responses against responseSchema, and reports
// loud readiness warnings for unbound aliases or unreachable gateways instead of silent failures.

const CACHE_NAME = "llm.gateway.idempotency"
const DEFAULT_BASE_URL = "http://127.0.0.1:8080/llm/v1"
const DEFAULT_CALL_TIMEOUT_MS = 60000
const DEFAULT_READINESS_TIMEOUT_MS = 10000

const memoryFallback = new Map()

function prop(name) {
    try {
        if (typeof System !== "undefined" && System && typeof System.getProperty === "function") {
            const v = System.getProperty(name)
            if (v != null && String(v).trim() !== "") return String(v).trim()
        }
    } catch (e) { /* ignore */ }
    try {
        if (typeof process !== "undefined" && process && process.env && process.env[name]) {
            const v = String(process.env[name]).trim()
            if (v) return v
        }
    } catch (e) { /* ignore */ }
    return ""
}

function defaultGatewayBaseUrl() {
    return (
        prop("moqui.llm.gateway.baseUrl") ||
        prop("MOQUI_LLM_GATEWAY_BASE_URL") ||
        DEFAULT_BASE_URL
    ).replace(/\/+$/, "")
}

function defaultApiKey() {
    return prop("moqui.llm.gateway.apiKey") || prop("MOQUI_LLM_GATEWAY_API_KEY") || ""
}

function normalizeBaseUrl(url) {
    const raw = String(url || defaultGatewayBaseUrl()).trim().replace(/\/+$/, "")
    if (!raw || !/^https?:\/\//i.test(raw)) {
        throw codedError("MODEL_INVALID_REQUEST", "gatewayBaseUrl must be an http(s) URL")
    }
    return raw
}

function codedError(code, message) {
    const err = new Error(code + ": " + message)
    err.code = code
    return err
}

function toPlain(value) {
    if (value == null) return value
    try {
        return JSON.parse(JSON.stringify(value))
    } catch (e) {
        return value
    }
}

function cacheStore() {
    try {
        if (typeof ec !== "undefined" && ec && ec.cache && typeof ec.cache.getCache === "function") {
            const c = ec.cache.getCache(CACHE_NAME)
            if (c) return c
        }
    } catch (e) { /* fallback to in-process map */ }
    return {
        get(k) { return memoryFallback.has(k) ? memoryFallback.get(k) : null },
        put(k, v) { memoryFallback.set(k, v) },
        remove(k) { memoryFallback.delete(k) },
        clear() { memoryFallback.clear() }
    }
}

function cacheKeyOf(alias, idempotencyKey) {
    return String(alias).trim() + "::" + String(idempotencyKey).trim()
}

function logWarn(msg) {
    try {
        if (typeof ec !== "undefined" && ec && ec.logger && typeof ec.logger.warn === "function") {
            ec.logger.warn(msg)
        }
    } catch (e) { /* ignore */ }
}

// Execute an HTTP request via ec.service.rest() (with allowInternal for local /llm/v1 gateway).
function httpRequest({method, url, headers, body, timeoutMs}) {
    const seconds = Math.max(1, Math.ceil((Number(timeoutMs) || DEFAULT_CALL_TIMEOUT_MS) / 1000))
    let req = ec.service.rest().method(method).uri(url).allowInternal().addHeader("Accept", "application/json").timeout(seconds)
    for (const [k, v] of Object.entries(headers || {})) {
        if (v != null && String(v) !== "") req = req.addHeader(k, String(v))
    }
    if (body != null) {
        req = req.contentType("application/json").text(typeof body === "string" ? body : JSON.stringify(body))
    }
    const resp = req.call()
    const status = Number(resp.statusCode != null ? resp.statusCode : resp.getStatusCode())
    const text = String(resp.text() || "")
    let json = null
    try { json = text ? JSON.parse(text) : null } catch (e) { json = null }
    return {status, text, json}
}

// Parse JSON from model text content (direct JSON first, then fenced ```json block).
function parseJsonContent(text) {
    const trimmed = String(text || "").trim()
    if (!trimmed) return {ok: false, error: "empty response content"}
    try {
        return {ok: true, value: JSON.parse(trimmed)}
    } catch (directErr) {
        const fenced = trimmed.match(/^```(?:json)?\s*\n?([\s\S]*?)\n?```$/i)
        if (fenced) {
            try {
                return {ok: true, value: JSON.parse(fenced[1].trim())}
            } catch (e) { /* fall through */ }
        }
        return {ok: false, error: String(directErr && directErr.message || directErr)}
    }
}

function typeMatches(expected, value) {
    if (expected === "null") return value === null
    if (expected === "array") return Array.isArray(value)
    if (expected === "object") return value !== null && typeof value === "object" && !Array.isArray(value)
    if (expected === "integer") return typeof value === "number" && Number.isInteger(value)
    if (expected === "number") return typeof value === "number" && Number.isFinite(value)
    if (expected === "string") return typeof value === "string"
    if (expected === "boolean") return typeof value === "boolean"
    return true
}

// Validate a parsed JSON value against a JSON Schema subset (type, required, properties, items, enum, bounds, additionalProperties).
function validateSchema(value, schema, path = "$") {
    const errors = []
    if (!schema || typeof schema !== "object") return errors

    if (schema.type !== undefined) {
        const allowed = Array.isArray(schema.type) ? schema.type : [schema.type]
        if (!allowed.some(t => typeMatches(t, value))) {
            errors.push(path + ": expected type " + allowed.join("|") + ", got " + (value === null ? "null" : Array.isArray(value) ? "array" : typeof value))
            return errors
        }
    }

    if (Array.isArray(schema.enum)) {
        const matched = schema.enum.some(entry => JSON.stringify(entry) === JSON.stringify(value))
        if (!matched) {
            errors.push(path + ": value " + JSON.stringify(value) + " is not in enum " + JSON.stringify(schema.enum))
        }
    }

    if (typeof value === "number" && Number.isFinite(value)) {
        if (typeof schema.minimum === "number" && value < schema.minimum) {
            errors.push(path + ": " + value + " is less than minimum " + schema.minimum)
        }
        if (typeof schema.maximum === "number" && value > schema.maximum) {
            errors.push(path + ": " + value + " exceeds maximum " + schema.maximum)
        }
    }

    if (typeof value === "string") {
        if (typeof schema.minLength === "number" && value.length < schema.minLength) {
            errors.push(path + ": string length " + value.length + " is less than minLength " + schema.minLength)
        }
        if (typeof schema.maxLength === "number" && value.length > schema.maxLength) {
            errors.push(path + ": string length " + value.length + " exceeds maxLength " + schema.maxLength)
        }
    }

    if (Array.isArray(value)) {
        if (typeof schema.minItems === "number" && value.length < schema.minItems) {
            errors.push(path + ": array length " + value.length + " is less than minItems " + schema.minItems)
        }
        if (typeof schema.maxItems === "number" && value.length > schema.maxItems) {
            errors.push(path + ": array length " + value.length + " exceeds maxItems " + schema.maxItems)
        }
        if (schema.items && typeof schema.items === "object") {
            for (let i = 0; i < value.length; i++) {
                errors.push(...validateSchema(value[i], schema.items, path + "[" + i + "]"))
            }
        }
    }

    if (value !== null && typeof value === "object" && !Array.isArray(value)) {
        if (Array.isArray(schema.required)) {
            for (const reqKey of schema.required) {
                if (!(reqKey in value) || value[reqKey] === undefined) {
                    errors.push(path + "." + reqKey + ": required property is missing")
                }
            }
        }
        const props = schema.properties && typeof schema.properties === "object" ? schema.properties : {}
        if (schema.additionalProperties === false) {
            for (const k of Object.keys(value)) {
                if (!(k in props)) {
                    errors.push(path + "." + k + ": additional property is not allowed")
                }
            }
        }
        for (const [k, propSchema] of Object.entries(props)) {
            if (k in value && value[k] !== undefined) {
                errors.push(...validateSchema(value[k], propSchema, path + "." + k))
            }
        }
    }

    return errors
}

function classifyHttpFailure(alias, status, jsonBody, rawText) {
    const errObj = jsonBody && jsonBody.error && typeof jsonBody.error === "object" ? jsonBody.error : null
    const errCode = String(errObj && errObj.code || "").toLowerCase()
    const errMsg = String(errObj && errObj.message || rawText || ("HTTP " + status)).slice(0, 400)
    if (status === 404 && (errCode === "model_not_found" || errCode === "alias_not_found" || /model.*not found|unknown.*alias/i.test(errMsg))) {
        return codedError("MODEL_ALIAS_UNBOUND", "Alias '" + alias + "' is not bound on the model gateway (" + errMsg + ")")
    }
    return codedError("MODEL_UNAVAILABLE", "Model gateway failed for alias '" + alias + "' with HTTP " + status + ": " + errMsg)
}

// Whether no model works for the current user: from outside, or a guarded account (docs/ai/Guarded-Accounts.md). The gateway
// knows only the key's user, so it is asked here. Nobody signed in is a job or the system.
function modelsRefused() {
    if (typeof ec === "undefined" || !ec || !ec.user || !ec.user.userId) return false
    if (ec.user.hasPermission("GUARDED_ACCOUNT")) return true
    const out = ec.service.sync().name("org.moqui.chat.ChatServices.get#ExternalUsers")
        .parameter("userIdList", [ec.user.userId]).disableAuthz().call()
    return !out || out.anyExternal !== false
}

function callModel(params) {
    if (modelsRefused()) throw codedError("MODEL_REFUSED", "The models are not available to this user")
    const alias = String(params && params.alias || "").trim()
    if (!alias) throw codedError("MODEL_INVALID_REQUEST", "alias is required")

    const rawMessages = params && params.messages
    const messages = Array.isArray(rawMessages) ? rawMessages.map(toPlain) : rawMessages ? Array.from(rawMessages).map(toPlain) : []
    if (!messages.length) throw codedError("MODEL_INVALID_REQUEST", "messages must be a non-empty list")

    const responseSchema = params && params.responseSchema ? toPlain(params.responseSchema) : null
    const idempotencyKey = params && params.idempotencyKey != null && String(params.idempotencyKey).trim() !== ""
        ? String(params.idempotencyKey).trim()
        : null
    const baseUrl = normalizeBaseUrl(params && params.gatewayBaseUrl)
    const apiKey = params && params.apiKey != null && String(params.apiKey).trim() !== ""
        ? String(params.apiKey).trim()
        : defaultApiKey()
    const timeoutMs = Number(params && params.timeoutMs) || DEFAULT_CALL_TIMEOUT_MS
    const transport = typeof (params && params.http) === "function" ? params.http : httpRequest

    // One-run-per-key idempotency check
    const store = cacheStore()
    const cacheKey = idempotencyKey ? cacheKeyOf(alias, idempotencyKey) : null
    if (cacheKey) {
        const hit = store.get(cacheKey)
        if (hit) {
            const parsedHit = typeof hit === "string" ? JSON.parse(hit) : toPlain(hit)
            return Object.assign({}, parsedHit, {cached: true, idempotencyKey})
        }
    }

    const requestBody = {
        model: alias,
        messages
    }
    if (params && params.temperature != null && params.temperature !== "") {
        requestBody.temperature = Number(params.temperature)
    }
    if (params && params.maxTokens != null && params.maxTokens !== "") {
        requestBody.max_tokens = Number(params.maxTokens)
    }
    if (responseSchema) {
        requestBody.response_format = {
            type: "json_schema",
            json_schema: {
                name: "structured_output",
                strict: true,
                schema: responseSchema
            }
        }
    }

    const headers = {}
    if (apiKey) headers["Authorization"] = "Bearer " + apiKey
    if (idempotencyKey) headers["Idempotency-Key"] = idempotencyKey

    let resp
    try {
        resp = transport({
            method: "POST",
            url: baseUrl + "/chat/completions",
            headers,
            body: requestBody,
            timeoutMs
        })
    } catch (e) {
        throw codedError("MODEL_UNAVAILABLE", "Model gateway at " + baseUrl + " is unreachable for alias '" + alias + "': " + String(e && e.message || e))
    }

    if (resp.status < 200 || resp.status >= 300) {
        throw classifyHttpFailure(alias, resp.status, resp.json, resp.text)
    }

    if (!resp.json || typeof resp.json !== "object") {
        throw codedError("MODEL_UNAVAILABLE", "Model gateway returned non-JSON payload for alias '" + alias + "'")
    }

    const choice = Array.isArray(resp.json.choices) && resp.json.choices[0]
    const message = choice && choice.message
    const content = message && typeof message.content === "string" ? message.content : ""
    if (!content.trim()) {
        throw codedError("MODEL_UNAVAILABLE", "Model gateway returned empty content for alias '" + alias + "'")
    }

    let parsed = null
    if (responseSchema) {
        const parsedResult = parseJsonContent(content)
        if (!parsedResult.ok) {
            throw codedError("MODEL_SCHEMA_MISMATCH", "Response from alias '" + alias + "' is not valid JSON: " + parsedResult.error)
        }
        const violations = validateSchema(parsedResult.value, responseSchema)
        if (violations.length) {
            throw codedError("MODEL_SCHEMA_MISMATCH", "Response from alias '" + alias + "' failed schema validation: " + violations.join("; "))
        }
        parsed = parsedResult.value
    } else {
        const maybeJson = parseJsonContent(content)
        if (maybeJson.ok) parsed = maybeJson.value
    }

    const result = {
        alias,
        model: String(resp.json.model || alias),
        content,
        parsed,
        usage: resp.json.usage && typeof resp.json.usage === "object" ? toPlain(resp.json.usage) : {},
        cached: false,
        idempotencyKey
    }

    if (cacheKey) {
        store.put(cacheKey, JSON.stringify(result))
    }

    return result
}

function checkReadiness(params) {
    const rawRequired = params && params.requiredAliases
    const requiredAliases = Array.from(rawRequired || []).map(a => String(a || "").trim()).filter(Boolean)
    const baseUrl = normalizeBaseUrl(params && params.gatewayBaseUrl)
    const apiKey = params && params.apiKey != null && String(params.apiKey).trim() !== ""
        ? String(params.apiKey).trim()
        : defaultApiKey()
    const timeoutMs = Number(params && params.timeoutMs) || DEFAULT_READINESS_TIMEOUT_MS
    const transport = typeof (params && params.http) === "function" ? params.http : httpRequest

    const headers = {}
    if (apiKey) headers["Authorization"] = "Bearer " + apiKey

    let resp
    try {
        resp = transport({
            method: "GET",
            url: baseUrl + "/models",
            headers,
            timeoutMs
        })
    } catch (e) {
        const warning = {
            state: "unavailable",
            code: "MODEL_UNAVAILABLE",
            alias: null,
            subject: "model-gateway",
            message: "Model gateway at " + baseUrl + " is unreachable (" + String(e && e.message || e) + "). Required aliases cannot answer: " + requiredAliases.join(", "),
            fixRoute: "llmGateway"
        }
        logWarn("ModelGateway readiness warning: " + warning.message)
        return {
            ready: false,
            availableAliases: [],
            missingAliases: requiredAliases,
            warnings: [warning],
            gatewayBaseUrl: baseUrl
        }
    }

    if (resp.status < 200 || resp.status >= 300 || !resp.json || !Array.isArray(resp.json.data)) {
        const detail = resp.json && resp.json.error && resp.json.error.message
            ? String(resp.json.error.message)
            : ("HTTP " + resp.status)
        const warning = {
            state: "failed",
            code: "MODEL_UNAVAILABLE",
            alias: null,
            subject: "model-gateway",
            message: "Model gateway at " + baseUrl + "/models failed (" + detail + "). Check that llm-facade gateway is enabled and credentials are valid.",
            fixRoute: "llmGateway"
        }
        logWarn("ModelGateway readiness warning: " + warning.message)
        return {
            ready: false,
            availableAliases: [],
            missingAliases: requiredAliases,
            warnings: [warning],
            gatewayBaseUrl: baseUrl
        }
    }

    const availableAliases = resp.json.data
        .map(item => (item && item.id != null ? String(item.id).trim() : ""))
        .filter(Boolean)
    const availableSet = new Set(availableAliases)
    const missingAliases = requiredAliases.filter(alias => !availableSet.has(alias))
    const warnings = missingAliases.map(alias => ({
        state: "warning",
        code: "MODEL_ALIAS_UNBOUND",
        alias,
        subject: "llm-alias:" + alias,
        message: "Required model alias '" + alias + "' is not bound on the model gateway at " + baseUrl + ". Bind it in llm-facade or System > LLM > Gateway.",
        fixRoute: "llmGateway"
    }))

    for (const w of warnings) {
        logWarn("ModelGateway readiness warning: " + w.message)
    }

    return {
        ready: missingAliases.length === 0 && warnings.length === 0,
        availableAliases,
        missingAliases,
        warnings,
        gatewayBaseUrl: baseUrl
    }
}

function clearCache(params) {
    const store = cacheStore()
    if (params && params.idempotencyKey && params.alias) {
        store.remove(cacheKeyOf(params.alias, params.idempotencyKey))
    } else {
        store.clear()
    }
    return {cleared: true}
}

const api = {
    CACHE_NAME,
    callModel,
    checkReadiness,
    clearCache,
    validateSchema,
    parseJsonContent,
    execute(op, params) {
        const ops = {callModel, checkReadiness, clearCache}
        if (!ops[op]) throw new Error("Unknown ModelGateway operation: " + op)
        return ops[op](params || {})
    }
}

if (typeof module !== "undefined" && module && module.exports) {
    module.exports = api
}
api
