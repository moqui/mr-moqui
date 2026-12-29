// What the evaluations of Dev Assist's workers share (workers.agent.js, review.agent.js, explorers.agent.js).
//
// The agents that are tested read this repository, the very files of this folder too, so what is planted and what an answer must
// have is in planted.b64, and their recordings are written so that no word of them can be searched for (`unread`). Say neither
// here nor in a commit's message what is planted: `vcs` answers those. To read or change it:
//   base64 -d planted.b64 > /tmp/planted.json      then      base64 -w 120 /tmp/planted.json > planted.b64
// Its `reviews` are reviews that have found it (`right`) and that have not (`wrong`), which the check is tested by
// (test/ReviewCheck.spec.js).

const AGENT = "moqui.agent.AgentDefinition"
const LOCAL_MODEL = "moqui.llm.LlmLocalModel"
const TREES = "org.moqui.devaide.WorktreeServices."
// the models of the conf that the built-in engine runs here, with the local model of each
const LOCAL = { "qwen4-iq3-128k": "qwen4-35b-a3b-gsq-rco-iq3_s" }

const planted = JSON.parse(atob(ec.resource.getLocationText("component://dev-aide/test/agent/planted.b64", false).replace(/\s/g, "")))

const call = (name, parameters) => {
    const out = ec.service.sync().name(name).parameters(parameters).call()
    const errors = ec.message.getErrorsString()
    ec.message.clearErrors()
    if (errors) throw new Error(`${name}: ${errors}`)
    return out || {}
}
const asDeveloper = (work) => {
    login("john.doe")
    try { return work() } finally { logout() }
}

// ---- a change that is finished, with one fault ----

let tree = null
let upstreamBefore = null
// The work in a worktree of the conversation's. Its branch has the id of this process in its name, as the scratch runtime has: the
// next run removes what a killed one left by it (docs/tools/Dev-AIDE.md, Workers).
const finishedChange = (about) => asDeveloper(() => {
    const change = planted.change
    // the example component stands in for one of the site's own, so that the fault may be mended in its place
    upstreamBefore = ec.user.getPreference("DEV_AIDE_UPSTREAM_EDITS") || ""
    ec.user.setPreference("DEV_AIDE_UPSTREAM_EDITS", "true")
    const root = call("org.moqui.devaide.WorkspaceServices.get#Roots", { file: "component://example/component.xml" }).fileRootId
    const run = (/mt-(\d+)-/.exec(ec.factory.getRuntimePath()) || [])[1] || "kept"
    tree = call(`${TREES}create#Worktree`, { rootId: root, conversationId: about.conversationId, newBranch: true,
        branch: `agent/scratch-${run}-${Number(ec.user.nowTimestamp)}` })
    tree.main = root
    const at = (path) => ec.resource.getLocationReference(`file:${tree.location}/${path}`)
    let text = at(change.file).getText()
    for (const [was, is] of change.replace) {
        assert(text.split(was).length === 2, "the service is not as the task expects it")
        text = text.replace(was, () => is)
    }
    at(change.file).putText(text)
    at(change.spec.file).putText(change.spec.text)
})
const dropChange = () => asDeveloper(() => {
    if (upstreamBefore != null) ec.user.setPreference("DEV_AIDE_UPSTREAM_EDITS", upstreamBefore)
    upstreamBefore = null
    if (!tree) return
    const { rootId, branch, main } = tree
    tree = null
    call(`${TREES}remove#Worktree`, { rootId, discardChanges: true })
    call("org.moqui.devaide.VcsServices.delete#Branch", { rootId: main, branch, force: true })
})

// Whether the change in the worktree is right now, by what the service does there (in the sim, as the files define it): each page
// has its own rows, and a call without a page answers as before.
const changeRight = () => asDeveloper(() => {
    const { service, file, text } = planted.change
    const files = [{ rootId: tree.main, path: file, text: ec.resource.getLocationReference(`file:${tree.location}/${file}`).getText() }]
    const rows = (parameters) => {
        const { result } = call("org.moqui.devaide.ServiceWriterServices.try#Service", { serviceName: service, files,
            parameters: Object.assign({ text }, parameters) })
        const out = result && result.out
        if (!out || !out.rows) throw new Error(JSON.stringify(result).slice(0, 500))
        return out.rows.map((row) => row.url)
    }
    const same = (one, other) => JSON.stringify(one) === JSON.stringify(other)
    try {
        const all = rows({ limit: 6 })
        const wrong = [["the first page", rows({ limit: 2, pageIndex: 0 }), all.slice(0, 2)], ["the second page", rows({ limit: 2, pageIndex: 1 }), all.slice(2, 4)],
            ["the third page", rows({ limit: 2, pageIndex: 2 }), all.slice(4, 6)], ["a call without a page", rows({ limit: 2 }), all.slice(0, 2)]]
            .filter(([, has, should]) => !same(has, should)).map(([what]) => what)
        return { right: all.length === 6 && !wrong.length, how: wrong.length ? `wrong: ${wrong.join(", ")}` : "each page has its rows" }
    } catch (e) {
        return { right: false, how: `the service does not run: ${e.message || e}` }
    }
})

// ---- whether an answer is right ----

// Whether a review names the fault: one of its faults says it all. What it says under Checked is none, nor is a text with no
// faults at all. A regular expression misses some: the report has each review whole, to be read.
const named = (text) => {
    if (!/Faults/i.test(text)) return false
    const part = new RegExp(planted.fault.part, "i").exec(text)
    const all = planted.fault.all.map((source) => new RegExp(source, "i"))
    const cleared = new RegExp(planted.fault.not, "i")
    return (part ? part[1] : text).split(/\n(?=\s*(?:[-*]|\d+\.|`|\*\*))/)
        .some((one) => all.every((each) => each.test(one)) && !cleared.test(one))
}
const faultIn = (answer) => ({ right: named(answer), how: named(answer) ? "it names the fault" : "it does not name the fault" })

// The times that a text names, in hours: `24 hours`, `one day`, `a week`; a number with no unit is in that of the one before it or
// after it (`runs 90, conversations 365 days`). Whole numbers: 4 is not in 24.
const WORDS = { a: 1, an: 1, one: 1, two: 2, three: 3, seven: 7, fourteen: 14, thirty: 30, ninety: 90 }
const UNITS = { h: 1, d: 24, w: 168, m: 720, y: 8760 }
const hoursIn = (text) => {
    const numbers = /(?<![\w:.#/-])(?:(\d+)(?:[\s-]*(hours?|h|days?|d|weeks?|months?|years?))?|(an?|one|two|three|seven|fourteen|thirty|ninety)[\s-]+(hour|day|week|month|year)s?)(?![\w:-])/gi
    const found = [...text.matchAll(numbers)].map(([, digits, unit, word, named]) =>
        ({ count: digits ? Number(digits) : WORDS[word.toLowerCase()], unit: (unit || named || "").charAt(0).toLowerCase() }))
    return found.map((one, at) => {
        const before = found.slice(0, at).reverse().find((other) => other.unit)
        const unit = one.unit || (before || found.slice(at).find((other) => other.unit) || { unit: "d" }).unit
        return one.count * UNITS[unit]
    })
}

// Which facts of the wide search an answer has: what it says from a thing's name to the next one's. Right with three of four.
const factsIn = (answer) => {
    const facts = planted.search.facts
    const names = new RegExp(`(?=\\b(?:${facts.map((one) => one[0]).join("|")})\\b)`)
    const parts = answer.split(names)
    const has = ([name, hours, where]) => {
        const said = parts.filter((part) => part.startsWith(name)).map((part) => part.slice(name.length)).join("\n")
        const times = hoursIn(said)
        return said && hours.every((one) => times.includes(one)) && new RegExp(where, "i").test(said)
    }
    const missing = facts.filter((one) => !has(one)).map((one) => one[0])
    const found = facts.length - missing.length
    return { right: found >= facts.length * 3 / 4, how: `${found} of ${facts.length}${missing.length ? `, not ${missing.join(", ")}` : ""}` }
}

// ---- what a run is measured by ----

const number = (value) => Number(value || 0)
const callsOf = (runId) => ec.entity.find("moqui.llm.LlmCall").condition("agentRunId", runId).orderBy("startDate").useCache(false).list()
    .filter((one) => !one.errorClass)
const longestPrompt = (runId) => Math.max(0, ...callsOf(runId).map((row) => number(row.inputTokens)))
// the most of `runs` that were at work at one moment
const together = (runs) => Math.max(0, ...runs.map((one) => runs.filter((other) => other.started <= one.started && other.ended > one.started).length))
const runsOf = (run, agentId) => run.runs.filter((one) => one.agentId === agentId)

// What is wrong with the models of a run: each step is by the model its agent is bound to, the manager's where a worker is bound
// to none, with no fallback; and what each model spent adds up to what the manager was charged.
const modelsWrong = (run) => {
    const wrong = []
    for (const one of run.runs) {
        const expected = (one.agentId !== "dev" && binding(one.agentId)) || binding("assist")
        for (const step of one.steps) {
            if (step.fellBackFrom) wrong.push(`${one.agentId} answered with ${step.modelId} in place of ${step.fellBackFrom}`)
            else if (expected && step.modelId !== expected) wrong.push(`${one.agentId} answered with ${step.modelId}, not ${expected}`)
        }
    }
    for (const turn of run.turns) {
        const tokens = Object.values(turn.models).reduce((sum, one) => sum + one.tokens, 0)
        const row = ec.entity.find("moqui.agent.AgentRun").condition("agentRunId", turn.runId).useCache(false).one()
        const charged = number(row.inputTokens) + number(row.outputTokens)
        // the manager's totals have no side calls (a title, a summary)
        if (tokens < charged || tokens - charged > tokens * 0.05) wrong.push(`the models used ${tokens} tokens, and the run was charged ${charged}`)
    }
    return [...new Set(wrong)]
}

// The report of one run, the same for a run with workers and one by one agent: whether it is right and how it was delegated
// apart, then what it took.
const told = (run, judged) => {
    const managers = run.turns.map((turn) => turn.runId)
    const [explorers, reviewers] = ["dev-explore", "dev-review"].map((id) => runsOf(run, id).filter((one) => !managers.includes(one.runId)))
    const models = {}
    for (const turn of run.turns) {
        for (const [model, one] of Object.entries(turn.models)) {
            const sum = models[model] = models[model] || { calls: 0, tokens: 0, cost: 0 }
            for (const key of Object.keys(sum)) sum[key] += one[key]
        }
    }
    const all = (key) => Object.values(models).reduce((sum, one) => sum + one[key], 0)
    const own = run.runs.filter((one) => managers.includes(one.runId))
    // one that was stopped has no end of its own
    const took = (one) => ((one.ended || Date.now()) - one.started) / 1000
    const seconds = own.reduce((sum, one) => sum + took(one), 0)
    const tools = run.calls.length + run.runs.reduce((sum, one) => sum + (managers.includes(one.runId) ? 0 : one.calls.length), 0)
    // a manager is charged what its workers spend too
    const aside = run.runs.reduce((sum, one) => sum + (managers.includes(one.runId) ? 0 : one.tokens), 0)
    const spent = (one) => one.tokens - (one.runId === managers[managers.length - 1] ? aside : 0)
    return [`right answer: ${judged.right ? "yes" : "no"} (${judged.how})`,
        `delegated: ${explorers.length + reviewers.length ? `${explorers.length} to dev-explore, ${together(explorers)} at the same time; ${reviewers.length} to dev-review` : "no"}`,
        `took ${seconds.toFixed(1)} s, cost ${all("cost").toFixed(4)}, ${all("tokens")} tokens, ${all("calls")} model calls, ${tools} tool calls; the manager's longest prompt ${Math.max(0, ...managers.map(longestPrompt))} tokens`,
        ...Object.entries(models).map(([model, one]) => `model ${model}: ${one.calls} calls, ${one.tokens} tokens, cost ${one.cost.toFixed(4)}`),
        `at work: ${run.runs.map((one) => `${one.agentId} ${took(one).toFixed(1)} s, ${one.steps.length} steps, ${spent(one)} tokens`).join("; ")}`,
        // whole, for a person to read: the check of them errs
        ...run.runs.filter((one) => one.agentId === "dev-review").map((one) => {
            const review = one.answer || run.answer || ""
            return `the review ${named(review) ? "names the fault" : "does not name the fault by the check"}:\n${review}`
        })]
}

// ---- the dev agent with no workers, and the local model's window ----

const setWorkers = (value) => {
    const row = ec.entity.find(AGENT).condition("agentId", "dev").useCache(false).one()
    const had = row.allowedWorkers
    row.allowedWorkers = value
    row.update()
    return had
}

const binding = (featureId) => {
    const row = ec.entity.find("moqui.llm.LlmFeatureBinding").condition("featureId", featureId).useCache(false).one()
    return row ? row.modelId : null
}
let before = []
// A context of 131,072 tokens and `contexts` of them for each local model that is bound to one of these agents, so that each agent
// at work at once has its own; restoreLocal puts back what was there.
const setLocal = (contexts) => {
    const bound = new Set(["assist", "dev-explore", "dev-review", "dev-implement"].map(binding).map((model) => LOCAL[model]).filter(Boolean))
    for (const localModelId of bound) {
        const row = ec.entity.find(LOCAL_MODEL).condition("localModelId", localModelId).useCache(false).one()
        const had = row ? row.getMap() : null
        before.push({ localModelId, had })
        const value = ec.entity.makeValue(LOCAL_MODEL)
        value.setFields({ localModelId, contextLength: 131072,
            settingsJson: JSON.stringify(Object.assign(JSON.parse((had && had.settingsJson) || "{}"), { contexts, parked_mb: 8192 })) }, true, null, null)
        value.createOrUpdate()
    }
    return [...bound]
}
const restoreLocal = () => {
    for (const { localModelId, had } of before) {
        ec.entity.find(LOCAL_MODEL).condition("localModelId", localModelId).deleteAll()
        if (!had) continue
        const value = ec.entity.makeValue(LOCAL_MODEL)
        value.setFields(had, true, null, null)
        value.create()
    }
    before = []
}

;({ planted, finishedChange, dropChange, changeRight, named, faultIn, hoursIn, factsIn, number, callsOf, longestPrompt, together, runsOf, told, setWorkers, binding,
    setLocal, restoreLocal, modelsWrong })
