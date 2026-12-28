// Real-boundary integration and planted-break tests for org.moqui.llm.ModelGatewayServices.
// Spins up a real local HTTP /llm/v1 server (GET /llm/v1/models + POST /llm/v1/chat/completions),
// executes both the real MR Moqui spec (when MOQUI_BIN is provided) and direct JS boundary checks,
// and proves 3 planted breaks turn the tests RED before confirming GREEN.
// Run: node runtime/components/base/framework/test/llm/model-gateway-integration.test.mjs
import assert from "node:assert/strict"
import fs from "node:fs"
import path from "node:path"
import vm from "node:vm"
import {execFile, execFileSync, spawn} from "node:child_process"
import {promisify} from "node:util"
import {fileURLToPath} from "node:url"

const execFileAsync = promisify(execFile)

const __dirname = path.dirname(fileURLToPath(import.meta.url))
const repoRoot = path.resolve(__dirname, "../../../../../..")
const gatewayJsPath = path.join(repoRoot, "runtime/components/base/framework/service/org/moqui/llm/ModelGateway.js")

// Runs the OpenAI-compatible /llm/v1 server in its own child process so synchronous HTTP callers
// (both the MR Moqui QuickJS runtime and Node sync tests) cross a real OS loopback socket boundary.
function startLocalGatewayServer(options = {}) {
    const config = JSON.stringify({
        models: options.models || ["fast-classifier", "structured-scorer", "bad-schema-model"],
        apiKey: options.apiKey || "test-gateway-key"
    })
    const serverScript = `
      const http = require("node:http");
      const cfg = JSON.parse(process.argv[1]);
      const models = cfg.models;
      const expectedKey = cfg.apiKey;
      const stats = {modelsCalls: 0, chatCalls: 0, byAlias: {}};
      const server = http.createServer((req, res) => {
        const url = new URL(req.url, "http://127.0.0.1");
        if (req.method === "GET" && url.pathname === "/__stats") {
          res.writeHead(200, {"Content-Type": "application/json"});
          res.end(JSON.stringify(stats));
          return;
        }
        const auth = req.headers["authorization"] || "";
        if (expectedKey && auth !== "Bearer " + expectedKey) {
          res.writeHead(401, {"Content-Type": "application/json"});
          res.end(JSON.stringify({error: {message: "Invalid API key", type: "invalid_request_error", code: "invalid_api_key"}}));
          return;
        }
        if (req.method === "GET" && url.pathname === "/llm/v1/models") {
          stats.modelsCalls++;
          res.writeHead(200, {"Content-Type": "application/json"});
          res.end(JSON.stringify({
            object: "list",
            data: models.map(id => ({id, object: "model", owned_by: "moqui-gateway"}))
          }));
          return;
        }
        if (req.method === "POST" && url.pathname === "/llm/v1/chat/completions") {
          let raw = "";
          req.on("data", chunk => { raw += chunk; });
          req.on("end", () => {
            stats.chatCalls++;
            const body = JSON.parse(raw || "{}");
            const alias = String(body.model || "");
            stats.byAlias[alias] = (stats.byAlias[alias] || 0) + 1;
            if (!models.includes(alias)) {
              res.writeHead(404, {"Content-Type": "application/json"});
              res.end(JSON.stringify({
                error: {message: "Unknown model alias " + alias, type: "invalid_request_error", code: "model_not_found"}
              }));
              return;
            }
            if (alias === "bad-schema-model") {
              res.writeHead(200, {"Content-Type": "application/json"});
              res.end(JSON.stringify({
                id: "chatcmpl-bad",
                object: "chat.completion",
                model: alias,
                choices: [{index: 0, message: {role: "assistant", content: JSON.stringify({score: "not-a-number"})}, finish_reason: "stop"}],
                usage: {prompt_tokens: 15, completion_tokens: 7, total_tokens: 22}
              }));
              return;
            }
            res.writeHead(200, {"Content-Type": "application/json"});
            res.end(JSON.stringify({
              id: "chatcmpl-ok-" + stats.chatCalls,
              object: "chat.completion",
              model: alias,
              choices: [{index: 0, message: {role: "assistant", content: JSON.stringify({score: 9, label: "fit", reasons: ["clear match"]})}, finish_reason: "stop"}],
              usage: {prompt_tokens: 42, completion_tokens: 18, total_tokens: 60}
            }));
          });
          return;
        }
        res.writeHead(404, {"Content-Type": "application/json"});
        res.end(JSON.stringify({error: {message: "Not found", code: "not_found"}}));
      });
      server.listen(0, "127.0.0.1", () => {
        process.stdout.write("READY:" + server.address().port + "\\n");
      });
    `

    return new Promise((resolve, reject) => {
        const child = spawn(process.execPath, ["-e", serverScript, config], {stdio: ["ignore", "pipe", "pipe"]})
        let buf = ""
        let settled = false
        child.stdout.setEncoding("utf8")
        child.stdout.on("data", chunk => {
            buf += chunk
            const m = buf.match(/READY:(\d+)/)
            if (m && !settled) {
                settled = true
                const port = Number(m[1])
                const baseUrl = `http://127.0.0.1:${port}/llm/v1`
                resolve({
                    port,
                    baseUrl,
                    statsUrl: `http://127.0.0.1:${port}/__stats`,
                    close: () => new Promise(r => {
                        child.once("exit", () => r())
                        child.kill("SIGTERM")
                    })
                })
            }
        })
        child.stderr.setEncoding("utf8")
        child.stderr.on("data", chunk => { if (!settled) reject(new Error(chunk)) })
        child.once("exit", code => { if (!settled) reject(new Error("gateway server exited early: " + code)) })
    })
}

function loadGatewayModuleFromSource(source) {
    const warnings = []
    const cacheMap = new Map()
    const sandbox = {
        module: {exports: {}},
        exports: {},
        ec: {
            logger: {warn: msg => warnings.push(String(msg))},
            cache: {
                getCache: () => ({
                    get: k => cacheMap.has(k) ? cacheMap.get(k) : null,
                    put: (k, v) => cacheMap.set(k, v),
                    remove: k => cacheMap.delete(k),
                    clear: () => cacheMap.clear()
                })
            }
        },
        console,
        JSON, Math, Date, Number, String, Boolean, Object, Array, Set, Map, RegExp, Error, TypeError
    }
    const mod = vm.runInNewContext(source, sandbox, {filename: "ModelGateway.js"})
    return {mod, warnings}
}

// Synchronous HTTP transport over real local HTTP server using node child sync helper
// so ModelGateway.js (which is synchronous in MR Moqui QuickJS) executes real TCP HTTP calls in Node too.
function makeSyncHttpTransport() {
    const helper = `
      const http = require('node:http');
      const reqData = JSON.parse(process.argv[1]);
      const u = new URL(reqData.url);
      const payload = reqData.body != null ? (typeof reqData.body === 'string' ? reqData.body : JSON.stringify(reqData.body)) : null;
      const headers = Object.assign({}, reqData.headers || {});
      if (payload != null) {
        headers['Content-Type'] = 'application/json';
        headers['Content-Length'] = Buffer.byteLength(payload);
      }
      const r = http.request({hostname: u.hostname, port: u.port, path: u.pathname + u.search, method: reqData.method, headers, timeout: reqData.timeoutMs || 5000}, res => {
        let text = '';
        res.setEncoding('utf8');
        res.on('data', c => text += c);
        res.on('end', () => {
          let json = null;
          try { json = text ? JSON.parse(text) : null } catch (e) {}
          process.stdout.write(JSON.stringify({status: res.statusCode, text, json}));
        });
      });
      r.on('timeout', () => { r.destroy(new Error('timeout')); });
      r.on('error', err => { process.stderr.write(err.message); process.exit(2); });
      if (payload != null) r.write(payload);
      r.end();
    `
    return function syncHttp(reqData) {
        const out = execFileSync(process.execPath, ["-e", helper, JSON.stringify(reqData)], {encoding: "utf8", timeout: 10000})
        return JSON.parse(out)
    }
}

function readStats(gw, syncHttp) {
    const resp = syncHttp({method: "GET", url: gw.statsUrl, timeoutMs: 3000})
    return resp.json
}

function runContractAssertions(mod, gw, apiKey, syncHttp) {
    mod.clearCache({})
    const beforeStats = readStats(gw, syncHttp)
    const startChatCalls = beforeStats.chatCalls
    const startModelsCalls = beforeStats.modelsCalls

    // 1. Readiness passes when all required aliases exist
    const readyOut = mod.checkReadiness({
        requiredAliases: ["fast-classifier", "structured-scorer"],
        gatewayBaseUrl: gw.baseUrl,
        apiKey,
        http: syncHttp
    })
    assert.equal(readyOut.ready, true, "expected ready=true")
    assert.equal(readyOut.missingAliases.length, 0, "expected no missingAliases")
    assert.equal(readyOut.warnings.length, 0, "expected no warnings")
    assert.equal(readStats(gw, syncHttp).modelsCalls - startModelsCalls, 1, "expected 1 real GET /models call")

    // 2. Missing alias returns ready=false with loud warning
    const missingOut = mod.checkReadiness({
        requiredAliases: ["fast-classifier", "unbound-alias"],
        gatewayBaseUrl: gw.baseUrl,
        apiKey,
        http: syncHttp
    })
    assert.equal(missingOut.ready, false, "expected ready=false when alias missing")
    assert.equal(missingOut.missingAliases.join(","), "unbound-alias", "expected missingAliases to list unbound-alias")
    assert.equal(missingOut.warnings.length, 1, "expected loud warning for unbound alias")
    assert.equal(missingOut.warnings[0].code, "MODEL_ALIAS_UNBOUND")
    assert.equal(missingOut.warnings[0].fixRoute, "llmGateway")

    // 3. Unreachable gateway returns ready=false with loud MODEL_UNAVAILABLE warning
    const downOut = mod.checkReadiness({
        requiredAliases: ["fast-classifier"],
        gatewayBaseUrl: "http://127.0.0.1:1/llm/v1",
        apiKey,
        timeoutMs: 1000,
        http: syncHttp
    })
    assert.equal(downOut.ready, false, "expected ready=false when gateway unreachable")
    assert.ok(downOut.warnings.length >= 1, "expected loud warning when gateway unreachable")
    assert.equal(downOut.warnings[0].code, "MODEL_UNAVAILABLE")

    // 4. callModel validates responseSchema and enforces 1 HTTP call for 2 invocations with same idempotencyKey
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
    const first = mod.callModel({
        alias: "structured-scorer",
        messages: [{role: "user", content: "Score item A"}],
        responseSchema: schema,
        idempotencyKey: "idem-key-alpha",
        gatewayBaseUrl: gw.baseUrl,
        apiKey,
        http: syncHttp
    })
    const second = mod.callModel({
        alias: "structured-scorer",
        messages: [{role: "user", content: "Score item A"}],
        responseSchema: schema,
        idempotencyKey: "idem-key-alpha",
        gatewayBaseUrl: gw.baseUrl,
        apiKey,
        http: syncHttp
    })
    assert.equal(first.cached, false)
    assert.equal(second.cached, true, "second call with same idempotencyKey must be cached")
    assert.equal(readStats(gw, syncHttp).chatCalls - startChatCalls, 1, "idempotencyKey must produce 1 HTTP POST for 2 invocations")
    assert.equal(JSON.stringify(first.parsed), JSON.stringify(second.parsed))
    assert.equal(first.parsed.score, 9)

    // 5. Malformed schema response fails loudly with MODEL_SCHEMA_MISMATCH
    assert.throws(
        () => mod.callModel({
            alias: "bad-schema-model",
            messages: [{role: "user", content: "Trigger schema mismatch"}],
            responseSchema: schema,
            gatewayBaseUrl: gw.baseUrl,
            apiKey,
            http: syncHttp
        }),
        /MODEL_SCHEMA_MISMATCH/,
        "malformed schema response must fail loudly with MODEL_SCHEMA_MISMATCH"
    )

    // 6. Unbound alias fails loudly with MODEL_ALIAS_UNBOUND
    assert.throws(
        () => mod.callModel({
            alias: "missing-alias",
            messages: [{role: "user", content: "Ping missing"}],
            gatewayBaseUrl: gw.baseUrl,
            apiKey,
            http: syncHttp
        }),
        /MODEL_ALIAS_UNBOUND/,
        "unbound alias must fail loudly with MODEL_ALIAS_UNBOUND"
    )
}

async function main() {
    const apiKey = "test-gateway-key"
    const gw = await startLocalGatewayServer({apiKey})
    const syncHttp = makeSyncHttpTransport()

    try {
        // Phase A: Run real MR Moqui spec inside the moqui binary against this real HTTP /llm/v1 server
        const moquiBin = process.env.MOQUI_BIN || ""
        if (moquiBin && fs.existsSync(moquiBin)) {
            console.log(`Running real MR Moqui spec ModelGateway.spec.js against ${gw.baseUrl} ...`)
            const {stdout} = await execFileAsync(moquiBin, ["test", "framework", "--spec", "ModelGateway", "--db", "none"], {
                cwd: repoRoot,
                env: Object.assign({}, process.env, {
                    MOQUI_RUNTIME: path.join(repoRoot, "runtime"),
                    MOQUI_LLM_GATEWAY_BASE_URL: gw.baseUrl,
                    MOQUI_LLM_GATEWAY_API_KEY: apiKey,
                    MOQUI_LLM_GATEWAY_UNREACHABLE_URL: "http://127.0.0.1:1/llm/v1"
                }),
                encoding: "utf8",
                timeout: 120000
            })
            process.stdout.write(stdout)
            const moquiStats = readStats(gw, syncHttp)
            assert.ok(moquiStats.modelsCalls >= 2, `expected real GET /llm/v1/models calls from moqui binary, got ${moquiStats.modelsCalls}`)
            assert.ok(moquiStats.chatCalls >= 3, `expected real POST /llm/v1/chat/completions calls from moqui binary, got ${moquiStats.chatCalls}`)
            console.log(`Real moqui spec HTTP boundary verified: modelsCalls=${moquiStats.modelsCalls}, chatCalls=${moquiStats.chatCalls}`)
        }

        // Phase B: Direct real-boundary assertions on ModelGateway.js
        const cleanSource = fs.readFileSync(gatewayJsPath, "utf8")
        const {mod: cleanMod} = loadGatewayModuleFromSource(cleanSource)
        runContractAssertions(cleanMod, gw, apiKey, syncHttp)
        console.log("GREEN: baseline ModelGateway contract assertions passed against real HTTP /llm/v1 server")

        // Phase C: Planted-break proofs (every guard must catch its planted break -> RED)
        const plantedBreaks = [
            {
                name: "disable-idempotency-check",
                target: "const hit = store.get(cacheKey)",
                replacement: "const hit = null /* planted break: idempotency disabled */",
                expectError: /idempotencyKey must produce 1 HTTP POST|must be cached/
            },
            {
                name: "swallow-missing-alias-warning",
                target: "const warnings = missingAliases.map(alias => ({",
                replacement: "const warnings = [].map(alias => ({ /* planted break: swallow warning */",
                expectError: /ready=false|loud warning/
            },
            {
                name: "drop-schema-validation",
                target: "const violations = validateSchema(parsedResult.value, responseSchema)",
                replacement: "const violations = [] /* planted break: schema validation dropped */",
                expectError: /MODEL_SCHEMA_MISMATCH/
            }
        ]

        for (const brk of plantedBreaks) {
            assert.ok(cleanSource.includes(brk.target), `planted break target missing for ${brk.name}`)
            const brokenSource = cleanSource.replace(brk.target, brk.replacement)
            const {mod: brokenMod} = loadGatewayModuleFromSource(brokenSource)
            let caught = null
            try {
                runContractAssertions(brokenMod, gw, apiKey, syncHttp)
            } catch (e) {
                caught = e
            }
            assert.ok(caught, `Planted break '${brk.name}' was NOT caught by tests!`)
            assert.match(String(caught.message || caught), brk.expectError, `Planted break '${brk.name}' failed with unexpected error: ${caught.message}`)
            console.log(`RED (expected): planted break '${brk.name}' caught -> ${String(caught.message).split("\n")[0]}`)
        }

        // Phase D: Confirm clean source is still GREEN after planted-break verification
        const {mod: restoredMod} = loadGatewayModuleFromSource(fs.readFileSync(gatewayJsPath, "utf8"))
        runContractAssertions(restoredMod, gw, apiKey, syncHttp)
        console.log("GREEN (restored): all real-boundary and planted-break proofs passed")
    } finally {
        await gw.close()
    }
}

main().catch(err => {
    console.error(err)
    process.exit(1)
})
