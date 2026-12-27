#!/usr/bin/env node
// The app gate (docs/tools/Gate.md): ./moq gate <component> [--commit sha].
//
// Runs the checks of standard.json on a gate copy of an app's data, with the component at a commit, and writes
// gate-result.json ({commit, rows: [{id, value, limit, ratchet, pass}]}). It prints PASS or FAIL per row and exits 1
// when a row fails, 2 when the gate itself could not run. App values live in the app's test/perf/: gate.json,
// ratchet.json and asks/. Node 22.13 or later, no packages.
import {spawn, spawnSync} from "node:child_process"
import {randomBytes} from "node:crypto"
import {
    chmodSync, closeSync, constants, copyFileSync, existsSync, lstatSync, mkdirSync, openSync, readFileSync, readdirSync,
    readlinkSync, realpathSync, rmSync, statSync, symlinkSync, writeFileSync
} from "node:fs"
import {homedir} from "node:os"
import {basename, dirname, join, resolve} from "node:path"
import {setTimeout as sleep} from "node:timers/promises"
import {fileURLToPath} from "node:url"
import {parseArgs} from "node:util"
import * as rules from "./rules.mjs"

const HERE = dirname(fileURLToPath(import.meta.url))
const ROOT = resolve(HERE, "../..")
const GATE_COMPONENT = join(HERE, "component", "app-gate")
const STEPS = ["data", "jobs", "walk", "load", "asks"]
const SPEC_TIMEOUT_MS = 2 * 3600 * 1000

const USAGE = `./moq gate <component> [options]
  component                 the component's directory, or its name under runtime/components
  --commit sha              the commit of the component's repository to gate (HEAD)
  --base sha                the base commit: its server error fingerprints are not new
  --data dir                a stopped embedded cluster directory, the gate data (MOQUI_GATE_DATA)
  --runtime dir             the source runtime (MOQUI_RUNTIME, else runtime/)
  --components dir          a directory to find depends-on components in (repeatable)
  --binary path             the moqui binary (target/release/moqui)
  --chromium path           the Chromium for the walk
  --profiles list           mobile,desktop
  --runs N                  walk runs per profile (standard.json: 3)
  --only list               steps: ${STEPS.join(",")} (all by default)
  --load-seconds N          the load's length (standard.json: 300)
  --allow-outbound          let the gate server call other hosts (off: the copy's account tokens stay on this machine)
  --write-ratchet           write the measured values as the app's ratchet.json
  --out dir                 the result directory (runtime/tmp/gate/<component>-<time>)
  --keep                    keep the gate runtimes and every file of the run`

/** A reason the gate cannot run, told without a stack. */
class GateError extends Error {}

const log = message => console.log(`gate: ${message}`)
const readLines = path => rules.linesOf(readFileSync(path, "utf8"))
const readJson = path => JSON.parse(readFileSync(path, "utf8"))
const writeJson = (path, value) => writeFileSync(path, JSON.stringify(value, null, 1) + "\n")
const show = value => (value == null ? "none" : String(value))

// ===== processes =====

const running = new Set()
let stoppedBy = null
for (const signal of ["SIGINT", "SIGTERM", "SIGHUP"]) {
    process.on(signal, () => {
        stoppedBy = signal
        for (const child of running) child.kill("SIGTERM")
    })
}

/** Start a program with its output in the file `output`; `done` is its exit code or the signal that ended it. */
function start(command, args, {env, output, stdin = "ignore"}) {
    const out = openSync(output, "w")
    const child = spawn(command, args, {cwd: ROOT, env, stdio: [stdin, out, out]})
    closeSync(out)
    running.add(child)
    const done = new Promise((ended, failed) => {
        child.once("error", failed)
        child.once("close", (code, signal) => ended(code ?? signal))
    }).finally(() => running.delete(child))
    // whoever waits for it hears of an error; until then it is not an unhandled one
    done.catch(() => {})
    return {child, done}
}

/** SIGTERM, which stops the run's own database, then SIGKILL after half a minute. */
async function kill({child, done}) {
    child.kill("SIGTERM")
    const forced = setTimeout(() => child.kill("SIGKILL"), 30000)
    await done
    clearTimeout(forced)
}

async function run(command, args, options) {
    const started = start(command, args, options)
    let timedOut = false
    const timer = setTimeout(() => {
        timedOut = true
        kill(started).catch(() => {})
    }, SPEC_TIMEOUT_MS)
    const exit = await started.done.finally(() => clearTimeout(timer))
    if (stoppedBy) throw new GateError(`stopped by ${stoppedBy}`)
    return timedOut ? "timeout" : exit
}

function git(repo, args, env = process.env) {
    const result = spawnSync("git", ["-C", repo, ...args], {encoding: "utf8", env, maxBuffer: 1 << 28})
    if (result.error) throw new GateError(`git: ${result.error.message}`)
    if (result.status !== 0) throw new GateError(`git ${args.join(" ")}: ${result.stderr.trim()}`)
    return result.stdout.trim()
}

// ===== the gate runtime =====

const isComponent = dir => existsSync(join(dir, "component.xml"))

function componentInfo(dir) {
    const info = rules.componentInfo(dir)
    return {...info, name: info.name || basename(dir)}
}

function findComponent(nameOrPath, runtime) {
    const places = [resolve(nameOrPath), ...["addon", "test", "base", "dev"].map(set => join(runtime, "components", set, nameOrPath))]
    const found = places.find(isComponent)
    if (!found) throw new GateError(`no component ${nameOrPath}: give its directory or a name under runtime/components`)
    return realpathSync(found)
}

/** A Map of name to directory of the components it depends on, transitively, from its own siblings (a repository with
 * several components), the source runtime's sets and the directories of --components. */
function resolveDepends(componentDir, runtime, extraDirs) {
    const found = new Map()
    const todo = [...componentInfo(componentDir).dependsOn]
    const parents = [dirname(componentDir), ...["addon", "test"].map(set => join(runtime, "components", set)), ...extraDirs]
    while (todo.length) {
        const name = todo.pop()
        if (found.has(name)) continue
        const place = parents.map(parent => join(parent, name)).find(isComponent)
        if (!place) {
            if (existsSync(join(runtime, "components", "base", name))) continue
            throw new GateError(
                `the component depends on ${name}, which is not in runtime/components (./moq component-get ${name}, or --components <dir with ${name}>)`
            )
        }
        found.set(name, realpathSync(place))
        todo.push(...componentInfo(place).dependsOn)
    }
    return found
}

/** The component's files at the commit, from its git repository, into dest: through an index of the gate's own, so that
 * neither the repository's index nor its files change. Answers the commit's id. */
function exportCommit(componentDir, commit, dest) {
    const sha = git(componentDir, ["rev-parse", "--verify", "--end-of-options", `${commit}^{commit}`])
    const prefix = git(componentDir, ["rev-parse", "--show-prefix"])
    const top = git(componentDir, ["rev-parse", "--show-toplevel"])
    const index = `${dest}.index`
    const env = {...process.env, GIT_INDEX_FILE: index}
    mkdirSync(dest)
    git(top, ["read-tree", `${sha}:${prefix.replace(/\/$/, "")}`], env)
    git(top, ["checkout-index", "--all", `--prefix=${dest}/`], env)
    rmSync(index, {force: true})
    if (!isComponent(dest)) throw new GateError(`${componentDir} has no component.xml at ${commit}`)
    return sha
}

/** Copy a directory tree with its modes (PostgreSQL refuses a data directory others can read), each file as a reflink
 * where the filesystem has them. */
function copyTree(from, to) {
    mkdirSync(to)
    for (const entry of readdirSync(from, {withFileTypes: true})) {
        const [source, dest] = [join(from, entry.name), join(to, entry.name)]
        if (entry.isDirectory()) copyTree(source, dest)
        else if (entry.isSymbolicLink()) symlinkSync(readlinkSync(source), dest)
        else if (entry.isFile()) copyFileSync(source, dest, constants.COPYFILE_FICLONE)
    }
    chmodSync(to, lstatSync(from).mode)
}

/** A link to a file or directory; on Windows, where a file's link needs a privilege, a junction or a copy. */
function link(target, path) {
    const real = realpathSync(target)
    if (statSync(real).isDirectory()) symlinkSync(real, path, "junction")
    else if (process.platform === "win32") copyFileSync(real, path)
    else symlinkSync(real, path)
}

const GATE_CONF = `<?xml version="1.0" encoding="UTF-8" ?>
<!-- The app gate's conf (scripts/gate/gate.mjs): the load-test conf's tarpits off and no login history. The scheduler,
    mail and telemetry switches are set in the gate's environment. -->
<moqui-conf xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xsi:noNamespaceSchemaLocation="http://moqui.org/xsd/mr-moqui-conf.xsd">
    <artifact-execution-facade>
        <artifact-execution type="AT_XML_SCREEN" tarpit-enabled="false"/>
        <artifact-execution type="AT_XML_SCREEN_TRANS" tarpit-enabled="false"/>
        <artifact-execution type="AT_SERVICE" tarpit-enabled="false"/>
    </artifact-execution-facade>
    <user-facade><login history-store="false"/></user-facade>
</moqui-conf>
`
const COMPONENTS_XML = `<?xml version="1.0" encoding="UTF-8" ?>
<components>
    <component-dir location="base"/>
    <component-dir location="addon"/>
</components>
`

/** The moqui binary on a gate runtime. */
class Moqui {
    constructor(binary, runtime, outbound) {
        this.binary = binary
        this.runtime = runtime
        this.files = join(runtime, "tmp", "gate")
        this.env = {
            ...process.env,
            MOQUI_RUNTIME: runtime,
            MOQUI_CONF: "conf/GateConf.xml",
            MOQUI_SHARED_RUNTIME: "off",
            moqui_conf__service_facade__scheduled_job_check_time: "0",
            moqui_conf__email_client__capture_sends: "true",
            moqui_conf__telemetry__enabled: "false"
        }
        if (!outbound) {
            // the gate copy holds the app's live account tokens: no call leaves this machine with them
            for (const key of ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"]) {
                this.env[key] = this.env[key.toLowerCase()] = "http://127.0.0.1:9"
            }
            this.env.NO_PROXY = this.env.no_proxy = "127.0.0.1,localhost,::1"
        }
    }

    /** The log lines of every process so far: a moqui test run and its server log warnings and errors on the console. */
    logLines() {
        const consoles = readdirSync(this.files).filter(name => name.endsWith(".console.txt")).sort()
        return consoles.flatMap(name => readLines(join(this.files, name)))
    }

    /**
     * Stop the copy's PostgreSQL. A run that ends stops its own, but the postmaster has a session of its own and
     * outlives a run that was stopped or timed out.
     */
    async stopDatabase() {
        const data = join(this.runtime, "db", "embedded", "data")
        const pidFile = join(data, "postmaster.pid")
        if (!existsSync(pidFile)) return
        const [pid, dir] = readLines(pidFile)
        // the file names its data directory: a pid of another cluster is left alone
        if (!/^\d+$/.test(pid) || !existsSync(dir) || realpathSync(dir) !== realpathSync(data)) return
        try {
            process.kill(Number(pid), "SIGINT") // PostgreSQL's fast shutdown
        } catch (err) {
            if (err.code === "ESRCH") return
            throw err
        }
        for (let waited = 0; existsSync(pidFile); waited += 100) {
            if (waited >= 60000) throw new GateError(`the PostgreSQL of ${data} (process ${pid}) does not stop`)
            await sleep(100)
        }
    }

    /** One `moqui test app-gate --db existing --spec <spec>` process, and the result the spec wrote. */
    async spec(spec, name, request, statsFile) {
        writeJson(join(this.files, `${name}.json`), request)
        const output = join(this.files, `${name}.console.txt`)
        const env = {...this.env, MOQUI_GATE_REQUEST: `${name}.json`}
        if (statsFile) env.MOQUI_SCRIPT_STATS_FILE = statsFile
        const exit = await run(this.binary, ["test", "app-gate", "--db", "existing", "--spec", spec], {env, output})
        const path = join(this.files, `${name}.result.json`)
        return {exit, output, result: existsSync(path) ? readJson(path) : null}
    }

    /** Start the server, after GatePrepare, and answer its url with a stop(). */
    async serve(request) {
        writeJson(join(this.files, "serve.json"), request)
        const ready = join(this.files, "ready.txt")
        const output = join(this.files, "serve.console.txt")
        const args = ["test", "app-gate", "--db", "existing", "--spec", "GatePrepare", "--serve", "127.0.0.1:0", "--ready-file", ready]
        const server = start(this.binary, args, {env: {...this.env, MOQUI_GATE_REQUEST: "serve.json"}, output, stdin: "pipe"})
        let exited = false
        const ended = server.done.catch(() => {}).then(() => (exited = true))
        let url = ""
        while (!exited && !url) {
            await Promise.race([sleep(250), ended])
            // written once the server listens
            if (existsSync(ready)) url = readFileSync(ready, "utf8").split("\n")[0].trim()
        }
        if (exited) throw new GateError(stoppedBy ? `stopped by ${stoppedBy}` : `the gate server did not start: see ${output}`)
        const stop = async () => {
            // the end of its standard input stops the server
            server.child.stdin.on("error", () => {})
            server.child.stdin.end()
            await Promise.race([ended, sleep(120000, null, {ref: false})])
            if (!exited) await kill(server)
        }
        return {url, stop}
    }
}

// ===== the checks =====

class Gate {
    constructor(component, options) {
        this.options = options
        this.standard = readJson(join(HERE, "standard.json"))
        this.rules = new Map(this.standard.rows.map(rule => [rule.id, rule]))
        this.runs = options.runs ?? this.standard.walk.runs
        this.steps = options.only ?? STEPS
        this.sourceRuntime = resolve(options.runtime ?? process.env.MOQUI_RUNTIME ?? join(ROOT, "runtime"))
        this.component = findComponent(component, this.sourceRuntime)
        this.name = componentInfo(this.component).name
        this.perf = join(this.component, "test", "perf")
        if (!existsSync(join(this.perf, "gate.json"))) throw new GateError(`no ${join(this.perf, "gate.json")} (docs/tools/Gate.md)`)
        this.app = readJson(join(this.perf, "gate.json"))
        const ratchet = join(this.perf, "ratchet.json")
        this.ratchet = existsSync(ratchet) ? (readJson(ratchet).rows ?? {}) : {}
        // the gate user may come from the environment, so a public app repository need not name a person
        this.user = process.env.MOQUI_GATE_USER || this.app.user
        if (!this.user) throw new GateError("no gate user: set user in test/perf/gate.json or MOQUI_GATE_USER")
        this.jobUser = process.env.MOQUI_GATE_JOB_USER || this.app.jobUser || this.user
        this.password = randomBytes(18).toString("base64url") + "9!"
        this.binary = resolve(options.binary ?? join(ROOT, "target", "release", "moqui"))
        if (!existsSync(this.binary)) throw new GateError(`no moqui binary at ${this.binary}: ./moq build, or pass --binary`)
        const data = options.data ?? (process.env.MOQUI_GATE_DATA || this.app.data)
        if (!data) throw new GateError("no gate data: pass --data <stopped cluster dir> or set MOQUI_GATE_DATA (docs/tools/Gate.md)")
        this.data = resolve(data.replace(/^~(?=$|[/\\])/, homedir()))
        if (!existsSync(join(this.data, "data", "PG_VERSION"))) {
            throw new GateError(`${this.data} is not an embedded cluster (no data/PG_VERSION)`)
        }
        if (existsSync(join(this.data, "data", "postmaster.pid"))) {
            throw new GateError(`${this.data} is in use or was not stopped (data/postmaster.pid): a copy of a running cluster is not whole`)
        }
        const stamp = new Date().toISOString().replace(/[-:]/g, "").replace("T", "-").slice(0, 15)
        this.work = resolve(options.out ?? join(this.sourceRuntime, "tmp", "gate", `${this.name}-${stamp}`))
        if (existsSync(this.work)) throw new GateError(`${this.work} is there already`)
        mkdirSync(this.work, {recursive: true})
        this.client = join(this.work, "client")
        this.rows = []
        this.evidence = {}
        this.ooms = []
        this.jsErrors = []
        this.http5xx = []
        this.requests = new Map()
        this.copies = []
    }

    async stopDatabases() {
        for (const moqui of this.copies) await moqui.stopDatabase()
    }

    // ----- rows

    /** Judge a value by a rule of the standard and keep its row. A limit of the standard is a value, or a word for one
     * the caller gives (a job's interval). */
    add(id, ruleId, value, {limit, evidence, error, unit, spread} = {}) {
        const rule = this.rules.get(ruleId)
        const standardLimit = typeof rule.limit === "string" ? null : rule.limit
        const row = {id, rule, value, limit: limit ?? standardLimit, unit: unit ?? rule.unit}
        if (error) row.error = error
        if (evidence) row.evidence = evidence
        if (spread !== undefined) row.spread = spread
        this.rows.push(rules.judge(row, this.ratchet, this.standard))
        return row
    }

    /** The app's own limit, when it is stricter than the standard's. */
    stricter(ruleId, appLimit) {
        const limit = this.rules.get(ruleId).limit
        if (appLimit == null) return limit
        return typeof limit === "number" ? Math.min(limit, appLimit) : appLimit
    }

    /** A row counting distinct texts, the first few as its evidence. */
    addCount(id, texts, {shown = 5, length = 160} = {}) {
        const evidence = [...new Set(texts.map(text => text.slice(0, length)))].sort().slice(0, shown).join("; ")
        this.add(id, id, texts.length, {evidence})
    }

    // ----- the runtime

    /**
     * A runtime of its own for one gate copy: links to the source runtime's conf files, base set and install; an addon
     * set with the component at the commit and its depends-on; the app-gate component; a copy of the data.
     */
    makeRuntime(label, commit) {
        const runtime = join(this.work, `runtime-${label}`)
        const addon = join(runtime, "components", "addon")
        for (const dir of ["conf", "log", "db", "tmp/gate", "components/addon"]) mkdirSync(join(runtime, dir), {recursive: true})
        const conf = join(this.sourceRuntime, "conf")
        for (const file of readdirSync(conf)) link(join(conf, file), join(runtime, "conf", file))
        writeFileSync(join(runtime, "conf", "GateConf.xml"), GATE_CONF)
        for (const name of ["install", "cert"]) {
            if (existsSync(join(this.sourceRuntime, name))) link(join(this.sourceRuntime, name), join(runtime, name))
        }
        link(join(this.sourceRuntime, "components", "base"), join(runtime, "components", "base"))
        writeFileSync(join(runtime, "components", "components.xml"), COMPONENTS_XML)
        // moqui test finds specs only in the fixed component sets, so app-gate is in addon.
        link(GATE_COMPONENT, join(addon, "app-gate"))
        const sha = exportCommit(this.component, commit, join(addon, this.name))
        for (const [name, dir] of resolveDepends(this.component, this.sourceRuntime, this.options.components ?? [])) {
            if (!existsSync(join(addon, name))) link(dir, join(addon, name))
        }
        log(`copy the gate data into ${join(runtime, "db", "embedded")}`)
        copyTree(this.data, join(runtime, "db", "embedded"))
        rmSync(join(runtime, "db", "embedded", "data", "postmaster.opts"), {force: true})
        // the cluster's password, and the keys its encrypted fields read with, are in the seal beside it
        const seal = join(dirname(this.data), "seal.json")
        if (existsSync(seal)) copyFileSync(seal, join(runtime, "db", "seal.json"))
        const moqui = new Moqui(this.binary, runtime, this.options["allow-outbound"])
        this.copies.push(moqui)
        return {moqui, sha}
    }

    prepareRequest(more) {
        const {removeSecondFactor = true} = this.app
        return {user: this.user, password: this.password, removeSecondFactor, counts: [], lookups: {}, ...more}
    }

    async prepare(moqui) {
        const {counts = [], lookups = {}} = this.app
        const {exit, output, result} = await moqui.spec("GatePrepare", "prepare", this.prepareRequest({counts, lookups}))
        if (!result) throw new GateError(`GatePrepare wrote no result (exit ${exit}): see ${output}`)
        if (!result.account) throw new GateError(`the gate copy is not prepared: ${result.errors.join("; ")}`)
        return result
    }

    // ----- the steps

    dataRows(prepared) {
        const production = new Map((this.app.counts ?? []).map(count => [count.id, count.production]))
        for (const {id, entity, count, error} of prepared.counts) {
            const limit = production.get(id)
            const row = this.add(`data.${id}`, "data.count", count, {error, evidence: `${entity}: ${show(count)} rows; production ${limit}`})
            Object.assign(row, {limit, comparison: ">=", pass: count != null && count >= limit})
        }
    }

    /** One job or service in a process of its own. A process with no result is an error. */
    async runItem(moqui, name, request, statsFile) {
        const {exit, output, result} = await moqui.spec("GateRun", name.replace(/[^\w.-]/g, "_"), request, statsFile)
        const errors = result ? result.errors : [`no result (exit ${exit})`]
        const ooms = rules.oomLines(readLines(output))
        this.ooms.push(...ooms)
        const heap = statsFile && existsSync(statsFile) ? rules.heapPeakMiB(readFileSync(statsFile, "utf8")) : null
        return {output, errors, ooms, times: result?.times ?? [], heap}
    }

    async runJob(moqui, job) {
        const {jobName, serviceName, cronExpression, parameters} = job
        const excluded = this.app.jobs?.exclude?.[jobName]
        if (excluded !== undefined) {
            this.add(`job.${jobName}.outcome`, "job.outcome", false, {error: `not run: ${excluded}`})
            return
        }
        log(`job ${jobName} (${serviceName})`)
        const request = {kind: "job", id: jobName, service: serviceName, parameters, user: this.jobUser, calls: 1}
        const {output, errors, ooms, times, heap} = await this.runItem(moqui, `job-${jobName}`, request, this.statsFile("job", jobName))
        this.evidence[`job.${jobName}`] = {console: output, errors: errors.slice(0, 3), oom: ooms.slice(0, 3)}
        const seconds = times.length ? rules.round(times[0] / 1000, 1) : null
        const problem = [...errors, ...ooms][0]
        const paused = job.paused === "Y" ? "paused in the data; " : ""
        this.add(`job.${jobName}.outcome`, "job.outcome", !problem, {evidence: problem?.slice(0, 300) ?? `${paused}${seconds} s`})
        let limit = null
        let error
        try {
            if (cronExpression) limit = rules.cronIntervalSeconds(cronExpression)
        } catch (err) {
            error = err.message
        }
        const evidence = `cron ${show(cronExpression)}, interval ${show(limit)} s`
        this.add(`job.${jobName}.seconds`, "job.seconds", seconds, {limit, error, evidence})
        this.add(`heap.job.${jobName}`, "heap.peak", heap, {limit: this.stricter("heap.peak", this.app.heapLimitMiB)})
        if (job.repeatCount === "1") {
            // a one-time job is a migration: it runs again on the same data, as after a failed deploy
            const again = await this.runItem(moqui, `job-${jobName}-again`, request)
            const [failure] = again.errors
            this.add(`job.${jobName}.again`, "job.outcome", !failure, {
                evidence: failure?.slice(0, 300) ?? "a second run on the migrated copy"
            })
        }
    }

    async runService(moqui, service, lookups) {
        const {name, id = name, calls = 20} = service
        log(`service ${name}`)
        const parameters = rules.fill(service.parameters ?? {}, lookups)
        const request = {kind: "service", id, service: name, parameters, user: this.user, calls}
        const {errors, times, heap} = await this.runItem(moqui, `service-${id}`, request, this.statsFile("service", id))
        this.add(`service.${id}.p95`, "service.p95", rules.percentile(times, 95), {
            limit: this.stricter("service.p95", service.limitMs),
            error: errors[0]?.slice(0, 300),
            evidence: `${times.length} calls, median ${show(rules.percentile(times, 50))} ms, max ${show(rules.percentile(times, 100))} ms`
        })
        this.add(`heap.service.${id}`, "heap.peak", heap, {limit: this.stricter("heap.peak", this.app.heapLimitMiB)})
    }

    statsFile(kind, id) {
        return join(this.work, `stats-${kind}-${id.replace(/[^\w.-]/g, "_")}.jsonl`)
    }

    /** Each job once, then each service `calls` times, each in a process of its own. */
    async runItems(moqui, lookups) {
        const component = join(moqui.runtime, "components", "addon", this.name)
        const jobs = rules.componentJobs(component, (path, err) => log(`skip ${path}: ${err.message}`))
        for (const job of jobs) await this.runJob(moqui, job)
        for (const service of this.app.services ?? []) await this.runService(moqui, service, lookups)
    }

    /** One client spec of app-gate against the gate server, and the JSON it wrote. */
    async clientSpec(spec, label, url, request, resultName) {
        mkdirSync(this.client, {recursive: true})
        const output = join(this.client, `${spec}-${label}.console.txt`)
        const file = join(GATE_COMPONENT, "test", "client", `${spec}.spec.js`)
        const args = ["test-client", file, "--server", url, "--out", this.client, "--timeout", "60"]
        if (this.options.chromium) args.push("--chromium", resolve(this.options.chromium))
        const exit = await run(this.binary, args, {env: {...process.env, MOQUI_TEST_GATE: JSON.stringify(request)}, output})
        const path = join(this.client, resultName)
        if (!existsSync(path)) throw new GateError(`${spec} wrote no result (exit ${exit}): see ${output}`)
        return readJson(path)
    }

    async walk(url, profileName, lookups) {
        const profile = this.standard.profiles[profileName]
        const screens = this.app.screens.map(screen => ({...screen, path: rules.fill(screen.path, lookups)}))
        const {user, password, runs} = this
        const {settleMs} = this.standard.walk
        const request = {profileName, profile, runs, settleMs, user, password, screens, actions: this.app.actions ?? [], screenshots: true}
        log(`walk ${profileName}: ${screens.length} screens x ${runs} runs`)
        return this.clientSpec("GateWalk", profileName, url, request, `walk-${profileName}.json`)
    }

    walkRows(walk, profileName) {
        const screens = Map.groupBy(walk.runs.flatMap(one => one.screens), screen => screen.id)
        for (const [id, runs] of screens) this.screenRows(`${profileName}.${id}`, runs)
        const actions = Map.groupBy(walk.runs.flatMap(one => one.screens.flatMap(screen => screen.actions ?? [])), action => action.id)
        for (const [id, runs] of actions) this.actionRows(`${profileName}.${id}`, id, runs)
    }

    screenRows(id, runs) {
        const rowsBefore = this.rows.length
        const limits = this.app.limits ?? {}
        const {screenshot, error: firstError} = runs[0]
        const failure = runs.find(one => one.error)?.error
        for (const key of ["lcp", "fcp", "ttfb", "tbt", "cls"]) {
            const {median, spread} = rules.medianSpread(runs.map(one => one[key]))
            const values = runs.map(one => (one[key] == null ? "none" : rules.round(one[key], 3))).join(", ")
            this.add(`${id}.${key}`, key, median === null ? null : rules.round(median, key === "cls" ? 3 : 0), {
                limit: this.stricter(key, limits[key]),
                error: median === null ? failure : undefined,
                evidence: `runs ${values}; spread ${show(spread)}` + (screenshot ? `; ${screenshot}` : ""),
                spread
            })
        }
        const images = runs.map(one => one.image ?? {})
        const most = (list, key) => Math.max(...list.map(item => item[key] ?? 0))
        this.add(`${id}.overflow`, "overflow", most(runs, "overflowPx"), {unit: "px", evidence: screenshot})
        const worst = images.find(image => image.worst?.length)?.worst[0]
        const literal = rules.round(most(images, "worstRatioLiteral"), 2)
        this.add(`${id}.image.ratio`, "image.ratio", rules.round(most(images, "worstRatio"), 2), {
            evidence: `${JSON.stringify(worst ?? null).slice(0, 300)}; literal reading (area x DPR): ${literal}`
        })
        this.add(`${id}.image.dimensions`, "image.dimensions", most(images, "missingDimensions"))
        this.add(`${id}.image.firstScreenMP`, "image.firstScreenMP", rules.round(most(images, "firstScreenMP"), 2))
        for (const {jsErrors = [], problems = {}, requests = []} of runs) {
            this.jsErrors.push(...jsErrors, ...(problems.js ?? []))
            this.http5xx.push(...(problems.http5xx ?? []))
            for (const request of requests) {
                const path = request.split("?")[0]
                this.requests.set(path, (this.requests.get(path) ?? 0) + 1)
            }
        }
        // a screen that was measured and still was not ready
        if (firstError && !this.rows.slice(rowsBefore).some(row => row.error)) {
            this.add(`${id}.shown`, "errors.js", 1, {error: firstError, evidence: screenshot})
        }
    }

    actionRows(id, actionId, runs) {
        const {median, spread} = rules.medianSpread(runs.map(one => one.ms))
        const errors = runs.map(one => one.error).filter(Boolean)
        const parts = [`runs ${runs.map(one => (one.ms == null ? "none" : rules.round(one.ms))).join(", ")}`]
        if (errors.length) parts.push(`errors: ${errors.slice(0, 2).join(", ")}`)
        parts.push(...runs.map(one => one.screenshot).filter(Boolean))
        this.add(`${id}.span`, "span", median === null ? null : rules.round(median), {
            limit: this.app.actions?.find(action => action.id === actionId)?.limitMs,
            error: median === null ? errors[0] : undefined,
            evidence: parts.join("; "),
            spread
        })
        const inp = rules.medianSpread(runs.map(one => one.inp || null)).median
        this.add(`${id}.inp`, "inp", inp === null ? null : rules.round(inp), {error: inp === null ? "no input event timed" : undefined})
    }

    async load(url) {
        const {peakRequestsPerSecond: peak, users = 20, p95LimitMs} = this.app.load ?? {}
        const {topRequests, multiplier, durationSeconds: standardSeconds} = this.standard.load
        const requests = [...this.requests].sort((a, b) => b[1] - a[1]).slice(0, topRequests).map(([path]) => ({path, name: path}))
        if (!peak || !requests.length) {
            const error = peak ? "the walk recorded no app request to replay" : "no load.peakRequestsPerSecond in gate.json"
            this.add("load.http5xx", "load.http5xx", null, {error})
            return
        }
        const rate = rules.round(peak * multiplier, 2)
        const durationSeconds = this.options["load-seconds"] ?? standardSeconds
        const {user, password} = this
        log(`load: ${requests.length} requests at ${rate}/s (${multiplier} x peak ${peak}/s) for ${durationSeconds} s`)
        const request = {user, password, rate, users, durationSeconds, requests}
        const stats = await this.clientSpec("GateLoad", "load", url, request, "load.json")
        const samples = JSON.stringify(stats.errorSamples ?? stats.samples ?? []).slice(0, 300)
        this.add("load.http5xx", "load.http5xx", stats.errors ?? 0, {
            evidence: `${stats.requests} requests at ${rate}/s; first errors: ${samples}`
        })
        const p95 = stats.latency?.p95
        this.add("load.p95", "load.p95", p95 == null ? null : rules.round(p95), {limit: p95LimitMs})
    }

    async serverSteps(moqui, lookups) {
        const [walk, load] = [this.steps.includes("walk"), this.steps.includes("load")]
        if (!walk && !load) return
        const server = await moqui.serve(this.prepareRequest())
        try {
            log(`gate server ${server.url}`)
            if (walk) {
                for (const profile of this.options.profiles) this.walkRows(await this.walk(server.url, profile, lookups), profile)
                this.addCount("errors.js", this.jsErrors)
            }
            if (load) await this.load(server.url)
            this.addCount("errors.http5xx", this.http5xx)
        } finally {
            await server.stop()
        }
    }

    /** The error fingerprints of the base commit's jobs and services, run again on a copy of their own. */
    async baseFingerprints() {
        const {base} = this.options
        if (!base) return new Map()
        log(`base run at ${base}: the jobs and the services again, for the server error fingerprints`)
        const {moqui} = this.makeRuntime("base", base)
        const kept = {rows: this.rows, ooms: this.ooms, evidence: this.evidence}
        Object.assign(this, {rows: [], ooms: [], evidence: {}})
        try {
            await this.runItems(moqui, (await this.prepare(moqui)).lookups)
        } finally {
            Object.assign(this, kept)
        }
        return rules.errorFingerprints(moqui.logLines())
    }

    async run() {
        const {moqui, sha} = this.makeRuntime("candidate", this.options.commit)
        this.commit = sha
        log(`gate runtime ${moqui.runtime}, ${this.name} at ${sha}`)
        const prepared = await this.prepare(moqui)
        this.evidence.prepare = prepared
        if (this.steps.includes("data")) this.dataRows(prepared)
        if (this.steps.includes("jobs")) await this.runItems(moqui, prepared.lookups)
        await this.serverSteps(moqui, prepared.lookups)
        const lines = moqui.logLines()
        this.addCount("oom.lines", [...new Set([...this.ooms, ...rules.oomLines(lines)])], {shown: 3, length: 500})
        const found = rules.errorFingerprints(lines)
        writeJson(join(this.work, "error-fingerprints.json"), Object.fromEntries(found))
        const base = await this.baseFingerprints()
        const added = [...found].filter(([key]) => !base.has(key)).map(([, entry]) => entry)
        const against = this.options.base ? `against base ${this.options.base}` : "no --base: every fingerprint counts"
        const examples = added.slice(0, 5).map(({count, example}) => `${count}x ${example.slice(0, 200)}`)
        this.add("errors.newServer", "errors.newServer", added.length, {evidence: [against, ...examples].join("; ")})
        if (this.steps.includes("asks")) {
            const screens = (this.app.screens ?? []).map(screen => screen.id)
            for (const {id, value, evidence} of rules.asksRows(join(this.perf, "asks"), screens)) {
                this.add(id, "asks.ledger", value, {evidence})
            }
        }
        const missing = this.rows.filter(row => row.ratchetMissing).map(row => row.id)
        const names = missing.slice(0, 8).join(", ") + (missing.length > 8 ? " ..." : "")
        this.add("ratchet.coverage", "ratchet.coverage", missing.length, {
            evidence: missing.length ? `no ratchet.json row for ${missing.length}: ${names}` : undefined
        })
        await this.stopDatabases()
        return this.finish()
    }

    // ----- the results

    finish() {
        const failed = this.rows.filter(row => !row.pass).length
        const path = join(this.work, "gate-result.json")
        writeJson(path, {
            commit: this.commit,
            component: this.name,
            base: this.options.base ?? null,
            data: this.data,
            profiles: this.options.profiles,
            runs: this.runs,
            finished: new Date().toISOString(),
            pass: !failed,
            rows: this.rows.map(({rule, ...row}) => row)
        })
        writeJson(join(this.work, "evidence.json"), this.evidence)
        if (this.options["write-ratchet"]) this.writeRatchet()
        const width = Math.max(...this.rows.map(row => row.id.length))
        for (const {pass, id, value, limit, ratchet, error} of this.rows) {
            const bound = show(limit) + (ratchet === null ? "" : ` / ratchet ${ratchet}`)
            console.log(`${pass ? "PASS" : "FAIL"}  ${id.padEnd(width)}  ${show(value)}  limit ${bound}${error ? `  (${error})` : ""}`)
        }
        console.log(`\n${failed ? "FAIL" : "PASS"}: ${this.rows.length - failed} of ${this.rows.length} rows pass. ${path}`)
        if (!this.options.keep) this.tidy()
        return failed ? 1 : 0
    }

    writeRatchet() {
        const rows = {...this.ratchet}
        for (const {id, rule, value, error, spread} of this.rows) {
            if (rule.ratchet && value != null && !error) rows[id] = {value, spread: spread ?? 0}
        }
        const path = join(this.perf, "ratchet.json")
        writeJson(path, {
            about: "Written by ./moq gate --write-ratchet; median of the runs and their spread",
            commit: this.commit,
            rows: Object.fromEntries(Object.entries(rows).sort(([a], [b]) => (a < b ? -1 : 1)))
        })
        log(`wrote ${Object.keys(rows).length} ratchet rows to ${path}`)
    }

    /**
     * Keep the results only: gate-result.json, evidence.json, the error fingerprints, the walk and load JSON and the
     * screenshots of failed rows. The gate runtimes (data copies, logs) go.
     */
    tidy() {
        const failed = this.rows.filter(row => !row.pass).map(row => row.evidence ?? "")
        for (const name of readdirSync(this.work)) {
            if (/^runtime-|^stats-.*\.jsonl$/.test(name)) rmSync(join(this.work, name), {recursive: true, force: true})
        }
        if (!existsSync(this.client)) return
        for (const name of readdirSync(this.client, {recursive: true})) {
            const path = join(this.client, name)
            if (path.endsWith(".png") && !failed.some(evidence => evidence.includes(path))) rmSync(path)
        }
    }
}

// ===== the command line =====

const text = {type: "string"}
const flag = {type: "boolean"}
const OPTIONS = {
    commit: {...text, default: "HEAD"},
    profiles: {...text, default: "mobile,desktop"},
    components: {...text, multiple: true},
    base: text, data: text, runtime: text, binary: text, chromium: text, runs: text, only: text, "load-seconds": text, out: text,
    "allow-outbound": flag, "write-ratchet": flag, keep: flag, help: {...flag, short: "h"}
}

function readArgs() {
    let parsed
    try {
        parsed = parseArgs({options: OPTIONS, allowPositionals: true})
    } catch (err) {
        throw new GateError(err.message)
    }
    const {values: options, positionals} = parsed
    if (options.help) return {help: true}
    if (positionals.length !== 1) throw new GateError(`name one component\n${USAGE}`)
    for (const name of ["runs", "load-seconds"]) {
        if (options[name] === undefined) continue
        if (!/^[1-9]\d*$/.test(options[name])) throw new GateError(`--${name} needs a whole number of at least 1, not ${options[name]}`)
        options[name] = Number(options[name])
    }
    const {profiles} = readJson(join(HERE, "standard.json"))
    for (const [name, known] of [["only", STEPS], ["profiles", Object.keys(profiles)]]) {
        if (options[name] === undefined) continue
        options[name] = options[name].split(",")
        const unknown = options[name].find(value => !known.includes(value))
        if (unknown !== undefined) throw new GateError(`--${name} has no ${unknown || "empty name"}: ${known.join(", ")}`)
    }
    return {component: positionals[0], options}
}

let gate
try {
    const {help, component, options} = readArgs()
    if (help) {
        console.log(USAGE)
    } else {
        gate = new Gate(component, options)
        process.exitCode = await gate.run()
    }
} catch (err) {
    console.error(`gate: ${err instanceof GateError ? err.message : err.stack}`)
    await gate?.stopDatabases().catch(failure => console.error(`gate: ${failure.message}`))
    if (gate) console.error(`gate: the run's files, with its copy of the data, stay in ${gate.work}: remove it when you have read them`)
    process.exitCode = 2
}
