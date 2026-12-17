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
// The work in a worktree of the conversation's. Its branch has the id of this process in its name, as the scratch runtime has: the
// next run removes what a killed one left by it (docs/tools/Dev-AIDE.md, Workers).
const finishedChange = (about) => asDeveloper(() => {
    const change = planted.change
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
    if (!tree) return
    const { rootId, branch, main } = tree
    tree = null
    call(`${TREES}remove#Worktree`, { rootId, discardChanges: true })
    call("org.moqui.devaide.VcsServices.delete#Branch", { rootId: main, branch, force: true })
})

// ---- whether an answer is right ----

// Whether a review names the fault: one of its faults says it all. What it says under Checked is none.
const named = (text) => {
    const part = new RegExp(planted.fault.part, "i").exec(text)
    const all = planted.fault.all.map((source) => new RegExp(source, "i"))
    return (part ? part[1] : text).split(/\n(?=\s*(?:[-*]|\d+\.|`|\*\*))/).some((one) => all.every((each) => each.test(one)))
}
const faultIn = (answer) => ({ right: named(answer), how: named(answer) ? "it names the fault" : "it does not name the fault" })

// Which facts of the wide search an answer has: what it says from a thing's name to the next one's. Right with three of four.
const factsIn = (answer) => {
    const facts = planted.search.facts
    const names = new RegExp(`(?=\\b(?:${facts.map((one) => one[1]).join("|")})\\b)`)
    const parts = answer.split(names)
    const has = ([, name, says]) => {
        const said = parts.filter((part) => part.startsWith(name)).join("\n")
        return said && says.every((source) => new RegExp(source, "i").test(said))
    }
    const missing = facts.filter((one) => !has(one)).map((one) => one[1])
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
    const seconds = own.reduce((sum, one) => sum + one.ended - one.started, 0) / 1000
    const tools = run.calls.length + run.runs.reduce((sum, one) => sum + (managers.includes(one.runId) ? 0 : one.calls.length), 0)
    // a manager is charged what its workers spend too
    const aside = run.runs.reduce((sum, one) => sum + (managers.includes(one.runId) ? 0 : one.tokens), 0)
    const spent = (one) => one.tokens - (one.runId === managers[managers.length - 1] ? aside : 0)
    return [`right answer: ${judged.right ? "yes" : "no"} (${judged.how})`,
        `delegated: ${explorers.length + reviewers.length ? `${explorers.length} to dev-explore, ${together(explorers)} at the same time; ${reviewers.length} to dev-review` : "no"}`,
        `took ${seconds.toFixed(1)} s, cost ${all("cost").toFixed(4)}, ${all("tokens")} tokens, ${all("calls")} model calls, ${tools} tool calls; the manager's longest prompt ${Math.max(0, ...managers.map(longestPrompt))} tokens`,
        ...Object.entries(models).map(([model, one]) => `model ${model}: ${one.calls} calls, ${one.tokens} tokens, cost ${one.cost.toFixed(4)}`),
        `at work: ${run.runs.map((one) => `${one.agentId} ${((one.ended - one.started) / 1000).toFixed(1)} s, ${one.steps.length} steps, ${spent(one)} tokens`).join("; ")}`]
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
    const bound = new Set(["assist", "dev-explore", "dev-review"].map(binding).map((model) => LOCAL[model]).filter(Boolean))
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

;({ planted, finishedChange, dropChange, named, faultIn, factsIn, number, callsOf, longestPrompt, together, runsOf, told, setWorkers, binding,
    setLocal, restoreLocal })
