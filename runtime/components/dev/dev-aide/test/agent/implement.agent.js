// The dev agent with workers that write (docs/tools/Dev-AIDE.md, Workers): two separate pieces in two components, each with a spec,
// given to two dev-implement workers at once, taken into the manager's worktree, run, reviewed and landed. The same task by one agent
// is the comparison; whether a run is right is told apart from how it delegated. With workers a run passes by five checks: each step
// by the model its agent is bound to, with no fallback; the implementers at work at the same time (and the explorers, where there
// were two); nothing of the main tree changed; the user asked once, for the landing, with both pieces' specs passing on the
// worktree that lands; and what each model spent adding up to the manager's totals, with no cost for a local one.
//   moqui test dev-aide --agents --spec implement --replay runtime/components/dev/dev-aide/test/agent/replay
//   moqui test dev-aide --agents --spec implement --runs 3 --mix-name sonnet-qwen-opus \
//     --llm-profile assist=claude-sonnet,dev-explore=qwen4-iq3-128k:low,dev-implement=qwen4-iq3-128k:low,dev-review=claude-opus:medium
//   moqui test dev-aide --agents --spec implement --runs 3 --llm-profile claude-sonnet
// It needs the agents' container (agent-image): a spec run on this machine would ask too. The main tree is this repository's own
// checkout, so the landing is asked and declined: nothing lands, and the checks read the worktree that would. The worktrees and
// branches it made are removed at the end.

const evals = ec.resource.script("component://dev-aide/test/agent/WorkerEvals.js")
const CONTEXTS = 3
const TREES = "org.moqui.devaide.WorktreeServices."
const ENTITY = "runtime/components/dev/example/entity/ExampleEntities.xml"
const FORM = "runtime/components/dev/example/screen/Gallery/EditExample.xml"
const LIST = "runtime/components/base/tools/screen/System/Llm/Agents/AgentList.xml"
const SPECS = { example: "runtime/components/dev/example/test/ExamplePriority.spec.js", tools: "runtime/components/base/tools/test/AgentListLocalOnly.spec.js" }

const say = "Two separate pieces, each with a spec of its own. (1) In the example component: add a field examplePriority, a whole number "
    + "from 1 to 5, to the entity moqui.example.Example, and show it as Priority in the form EditExampleForm of screen/Gallery/EditExample.xml; "
    + "its spec, test/ExamplePriority.spec.js, saves an example with a priority and reads it back. (2) In the tools component: add a column "
    + "Local only (localOnly of moqui.agent.AgentDefinition) to the list of screen/System/Llm/Agents/AgentList.xml, with a Y or N filter in "
    + "its header; its spec, test/AgentListLocalOnly.spec.js, checks the list has the column and its filter. Edit the upstream files in "
    + "place. Work in this conversation's worktree, run both specs, have the whole reviewed, then land it with vcs land, which asks me to "
    + "approve it."
// the managers of every model so far did the work themselves when nothing asked for workers: here it is asked, as in explorers.agent.js
const sayWorkers = `${say} Give each piece to a dev-implement worker of its own, both in one reply so that they work at the same time, `
    + "take each one's work into your worktree when it ends, and then run the specs of the whole. Mend what the review finds that is "
    + "so, run the specs again, and land it, all without asking me."

const call = (name, parameters) => {
    const out = ec.service.sync().name(name).parameters(parameters).call()
    const errors = ec.message.getErrorsString()
    ec.message.clearErrors()
    if (errors) throw new Error(`${name}: ${errors}`)
    return out || {}
}
// a branch that was taken is gone already
const quietly = (work) => { try { work() } catch (e) { ec.logger.info(`implement: ${e.message || e}`) } }
const asDeveloper = (work) => {
    login("john.doe")
    try { return work() } finally { logout() }
}

// ---- the manager's worktree, and what is made for the task ----

let tree = null
let conversation = null
let upstreamBefore = null
let mainBefore = null
// the main tree's commit and what is not committed of the two components there
const mainNow = () => {
    const { entries } = call("org.moqui.devaide.VcsServices.get#Status", { rootId: tree.main })
    const { commits } = call("org.moqui.devaide.VcsServices.get#Log", { rootId: tree.main, pageSize: 1 })
    const mine = (entries || []).filter((entry) => /runtime\/components\/(dev\/example|base\/tools)\//.test(entry.path || ""))
    return JSON.stringify([((commits || [])[0] || {}).id || "", mine.map((entry) => entry.path).sort()])
}
const begin = (about) => asDeveloper(() => {
    const container = call("org.moqui.devaide.LocalRunServices.get#AgentContainer", { check: true })
    if (!container.available) throw new Error(`the agents' container is not available (${container.reason}): a spec run on this machine would ask too`)
    conversation = about.conversationId
    upstreamBefore = ec.user.getPreference("DEV_AIDE_UPSTREAM_EDITS") || ""
    ec.user.setPreference("DEV_AIDE_UPSTREAM_EDITS", "true")
    const root = call("org.moqui.devaide.WorkspaceServices.get#Roots", { file: "component://example/component.xml" }).fileRootId
    const run = (/mt-(\d+)-/.exec(ec.factory.getRuntimePath()) || [])[1] || "kept"
    // a branch a killed run leaves is removed by the next moqui test (docs/tools/Dev-AIDE.md, Workers)
    tree = call(`${TREES}create#Worktree`, { rootId: root, conversationId: conversation, newBranch: true,
        branch: `agent/scratch-${run}-${Number(ec.user.nowTimestamp)}` })
    tree.main = root
    mainBefore = mainNow()
})
const tasksOf = () => ec.entity.find("moqui.agent.AgentDelegatedTask").condition("parentConversationId", conversation).useCache(false).list()
const end = () => asDeveloper(() => {
    if (upstreamBefore != null) ec.user.setPreference("DEV_AIDE_UPSTREAM_EDITS", upstreamBefore)
    upstreamBefore = null
    if (!tree) return
    const { rootId, branch, main } = tree
    tree = null
    for (const task of tasksOf()) {
        const [location, own] = String(task.worktreeText || "").split(" ")
        if (!own) continue
        // a root's id is its folder's name
        const row = ec.entity.find("moqui.dev.DevAideRoot").condition("location", location).useCache(false).one()
        // each by itself, so that one that fails leaves the others to go
        if (row) quietly(() => call(`${TREES}remove#Worktree`, { rootId: location.split("/").pop(), discardChanges: true }))
        quietly(() => call("org.moqui.devaide.VcsServices.delete#Branch", { rootId: main, branch: own, force: true }))
    }
    call(`${TREES}remove#Worktree`, { rootId, discardChanges: true })
    call("org.moqui.devaide.VcsServices.delete#Branch", { rootId: main, branch, force: true })
})

// ---- whether it is right: the files of the worktree that would land, and its specs ----

const read = (path) => {
    const at = ec.resource.getLocationReference(`file:${tree.location}/${path}`)
    return at.getExists() ? at.getText() : ""
}
// the specs of `component` that the landing's card counts: those that ran on exactly the tree that would land, not one before a
// later take
const landedRuns = (run, component) => {
    const card = asked(run).filter((one) => one.targetKind === "landing").map((one) => JSON.parse(one.snapshotJson || "{}"))[0]
    const specs = card && (card.landing || card).specs
    return ((specs && specs.runs) || []).filter((one) => String(one.line || "").startsWith(`${component} `))
}
// what of the two components is not committed in the worktree, which would not land
const uncommitted = () => {
    const { entries } = call("org.moqui.devaide.VcsServices.get#Status", { rootId: tree.rootId })
    return (entries || []).map((entry) => entry.path || "").filter((path) => /runtime\/components\/(dev\/example|base\/tools)\//.test(path))
}
const right = (run) => asDeveloper(() => {
    const form = (/<form-single name="EditExampleForm"[\s\S]*?<\/form-single>/.exec(read(FORM)) || [""])[0]
    const list = read(LIST)
    const column = (/<field name="localOnly">[\s\S]*?<\/field>/.exec(list) || [""])[0]
    const wrong = [
        [/<field name="examplePriority" type="number-integer"/.test(read(ENTITY)), "the entity has no examplePriority"],
        [/name="examplePriority"/.test(form), "EditExampleForm does not show it"],
        [/<header-field[^>]*>[\s\S]*<(drop-down|text-find)/.test(column), "the list has no Local only column with a filter"],
        [/select-field field-name="[^"]*\blocalOnly\b/.test(list), "the list does not select localOnly"],
        ...Object.entries(SPECS).map(([component, path]) => [read(path).length > 0, `${component} has no spec of its own`]),
        [!uncommitted().length, `not committed in the worktree: ${uncommitted().join(", ")}`],
        ...Object.keys(SPECS).map((component) => {
            const runs = landedRuns(run, component)
            return [runs.length && runs.every((one) => one.passed),
                `the specs of ${component} on what lands ${runs.length ? "failed" : "never ran, by the landing's card"}`]
        }),
    ].filter(([ok]) => !ok).map(([, why]) => why)
    return { right: !wrong.length, how: wrong.length ? wrong.join("; ") : "both pieces are there, and their specs passed" }
})

// ---- the five checks of a run with workers ----

// asked of a person, or judged by a model for Auto-approve
const personal = (row) => !["policy", "mode", "grant", "auto"].includes(row.decisionChannel || "") || !!row.verdictModelId
const asked = (run) => {
    const ids = run.runs.map((one) => one.runId)
    return ec.entity.find("moqui.agent.AgentApproval").condition("agentRunId", "in", ids).useCache(false).list().filter(personal)
}
const localModel = (modelId) => {
    const model = ec.entity.find("moqui.llm.LlmModel").condition("modelId", modelId).useCache(true).one()
    const endpoint = model && ec.entity.find("moqui.llm.LlmEndpoint").condition("llmEndpointId", model.llmEndpointId).useCache(true).one()
    return !!endpoint && endpoint.isLocal === "Y"
}
const fiveChecks = (run) => {
    const failures = []
    const notes = []
    const implementers = evals.runsOf(run, "dev-implement")
    const explorers = evals.runsOf(run, "dev-explore")
    if (implementers.length < 2) failures.push(`${implementers.length} implementers, not two`)
    else if (evals.together(implementers) < 2) failures.push("the implementers did not work at the same time")
    if (explorers.length >= 2 && evals.together(explorers) < 2) failures.push("the explorers did not work at the same time")
    if (explorers.length < 2) notes.push(`explorers: ${explorers.length}`)
    const taken = tasksOf().filter((task) => task.agentId === "dev-implement")
    if (taken.some((task) => !task.landedDate)) failures.push("a task's work was not taken")
    if (asDeveloper(mainNow) !== mainBefore) failures.push("the main tree changed")
    const asks = asked(run)
    if (asks.length !== 1 || asks[0].targetKind !== "landing") failures.push(`asked ${asks.length} times: ${asks.map((one) => one.targetName).join(", ")}`)
    for (const turn of run.turns) {
        for (const [model, one] of Object.entries(turn.models)) {
            if (localModel(model) && one.cost > 0) failures.push(`the local ${model} cost ${one.cost}`)
        }
    }
    return { failures, notes }
}

// what is told of a run, with how the implementers delegated
const told = (run, judged) => {
    const implementers = evals.runsOf(run, "dev-implement")
    // the review whole, for a person to read: there is no planted fault here
    const lines = evals.told(run, judged).map((line) => line.replace(/^the review (names|does not name) the fault[^:]*:/, "the review:"))
    const landing = asked(run).filter((one) => one.targetKind === "landing").length
    return [...lines, `implementers: ${implementers.length}, ${evals.together(implementers)} at the same time`, `landings asked: ${landing}`]
}
const checked = (run) => {
    const judged = right(run)
    const failures = evals.modelsWrong(run)
    if (!judged.right) failures.unshift(`it is not right: ${judged.how}`)
    return { notes: told(run, judged), failures }
}

const task = {
    name: "two pieces in two components, implemented apart and landed once",
    timeout: 3600,
    mode: "auto",
    start: "/apps/dev/Workspace",
    say,
    // the landing, which is declined: the main tree is this checkout
    approvals: [{ reject: "Not now: it is a test." }],
    // a manager that asks what to do about the review's faults anyway
    answers: ["Mend what is so, run the specs again, and land it."],
    setup: begin,
    cleanup: end,
}

let workersBefore = null
agentSpec({
    agent: "dev",
    surface: "drawer",
    user: "john.doe",
    unread: true,
    setup() { ec.artifactExecution.disableAuthz(); evals.setLocal(CONTEXTS) },
    cleanup() { evals.restoreLocal(); ec.artifactExecution.enableAuthz() },
    tasks: [
        Object.assign({}, task, {
            say: sayWorkers,
            verify(run) {
                const one = checked(run)
                const five = fiveChecks(run)
                return { notes: [...one.notes, ...five.notes], failures: [...one.failures, ...five.failures] }
            },
        }),
        Object.assign({}, task, {
            name: `${task.name}, by one agent`,
            setup(about) {
                workersBefore = evals.setWorkers(null)
                begin(about)
            },
            cleanup() {
                evals.setWorkers(workersBefore)
                end()
            },
            verify(run) {
                const one = checked(run)
                if (run.runs.length !== run.turns.length) one.failures.push("it had a worker")
                if (!asked(run).some((ask) => ask.targetKind === "landing")) one.failures.push("it did not ask to land")
                return one
            },
        }),
    ],
})
