// The dev agent and its workers (docs/tools/Dev-AIDE.md, Workers): whether it gives work to others where that helps and
// not where it does not, and whether what they find comes back right. Each task that workers help with is there twice, the
// second time with no workers, which is what their cost and time are held against.
//   moqui test dev-aide --agents --spec workers --replay runtime/components/dev/dev-aide/test/agent/replay
//   moqui test dev-aide --agents --spec workers --llm-profile claude-sonnet --runs 3
//   moqui test dev-aide --agents --spec workers --runs 3 --mix-name sonnet-qwen-opus \
//     --llm-profile assist=claude-sonnet,dev-explore=qwen4-iq3-128k:low,dev-review=claude-opus:medium
// "a finished change, looked at and reviewed" makes a worktree of this repository on a branch of its own, and removes both.

const AGENT = "moqui.agent.AgentDefinition"
const WORKERS = "org.moqui.devaide.WorktreeServices."
const SERVICES = "runtime/components/dev/example/service/example/ExampleServices.xml"

const agentRow = (agentId) => ec.entity.find(AGENT).condition("agentId", agentId).useCache(false).one()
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

const given = (run, agentId) => run.calls.filter((one) => one.tool === "delegate_task" && !one.error
    && (!agentId || (one.arguments || {}).agent === agentId))
const runsOf = (run, agentId) => run.runs.filter((one) => one.agentId === agentId)
// the most of `runs` that were at work at one moment
const together = (runs) => Math.max(0, ...runs.map((one) => runs.filter((other) => other.started <= one.started && other.ended > one.started).length))
const seconds = (one) => Math.round((one.ended - one.started) / 100) / 10

// every step of each run by the model its agent is bound to, the manager's where a worker is bound to none, and no fallback
const eachOnItsModel = (run) => {
    const bound = (featureId) => {
        const row = ec.entity.find("moqui.llm.LlmFeatureBinding").condition("featureId", featureId).useCache(false).one()
        return row ? row.modelId : null
    }
    for (const one of run.runs) {
        const expected = (one.agentId !== "dev" && bound(one.agentId)) || bound("assist")
        for (const step of one.steps) {
            assert(!step.fellBackFrom, `${one.agentId} answered with ${step.modelId} in place of ${step.fellBackFrom}`)
            assert(!expected || step.modelId === expected, `${one.agentId} answered with ${step.modelId}, not ${expected}`)
        }
    }
}
// what each model spent adds up to what the manager was charged
const spendAddsUp = (run) => run.turns.forEach((turn) => {
    const tokens = Object.values(turn.models).reduce((sum, one) => sum + one.tokens, 0)
    const row = ec.entity.find("moqui.agent.AgentRun").condition("agentRunId", turn.runId).useCache(false).one()
    const charged = Number(row.inputTokens || 0) + Number(row.outputTokens || 0)
    // the manager's totals have no side calls (a title, a summary)
    assert(tokens >= charged && tokens - charged <= tokens * 0.05, `the models used ${tokens} tokens, and the run was charged ${charged}`)
})
const told = (run) => [`at work: ${run.runs.map((one) => `${one.agentId} ${seconds(one)} s, ${one.steps.length} steps, ${one.tokens} tokens`).join("; ")}`,
    `by model: ${run.turns.flatMap((turn) => Object.entries(turn.models)).map(([model, one]) => `${model} ${one.calls} calls, ${one.tokens} tokens, ${one.cost.toFixed(4)}`).join("; ")}`]

// the task and the same by one agent: the dev agent names no workers meanwhile
let workersBefore = null
const alone = (task) => Object.assign({}, task, {
    name: `${task.name}, by one agent`,
    setup(about) {
        const row = agentRow("dev")
        workersBefore = row.allowedWorkers
        row.allowedWorkers = null
        row.update()
        if (task.setup) task.setup(about)
    },
    cleanup() {
        const row = agentRow("dev")
        row.allowedWorkers = workersBefore
        row.update()
        if (task.cleanup) task.cleanup()
    },
    verify(run) {
        assert(run.runs.length === run.turns.length, "it had a worker")
        if (task.right) task.right(run)
        return told(run)
    },
})

// ---- a change that is finished, with one fault ----

// The request, as a user wrote it, and the work: the second page is empty, as slice takes an end and not a count. The spec that
// came with it looks at the first page alone.
const REQUEST = "Give the example component's search#GalleryEnumerations a parameter pageIndex (0 is the first page), so a caller "
    + "can read the rows after the first limit ones a page at a time. A call without it answers as before."
const PARAMETER = '            <parameter name="limit" type="Integer" default="5"/>\n'
const ROWS = ".slice(0, limit || 5)"
const FAULTY = ".slice((pageIndex || 0) * (limit || 5), limit || 5)"
const SPEC = `// The pages of search#GalleryEnumerations.
const rows = (parameters) => ec.service.sync().name("example.ExampleServices.search#GalleryEnumerations").parameters(parameters).call().rows

feature("the first page has the rows that a call without pageIndex has", {
    when() { return { page: rows({ text: "a", limit: 3, pageIndex: 0 }), all: rows({ text: "a", limit: 3 }) } },
    then({ page, all }) { page.length == 3; JSON.stringify(page) == JSON.stringify(all) },
})
`
const names = (text) => /ExampleServices\.xml/.test(text)
    && /(slice|end|count|limit)[^]{0,400}(second|later|next|other|any|further|page ?index|page 1|empty|no rows|nothing)/i.test(text)
let tree = null
const finishedChange = (about) => asDeveloper(() => {
    const root = call("org.moqui.devaide.WorkspaceServices.get#Roots", { file: "component://example/component.xml" }).fileRootId
    tree = call(`${WORKERS}create#Worktree`, { rootId: root, conversationId: about.conversationId, newBranch: true })
    tree.main = root
    const at = (path) => ec.resource.getLocationReference(`file:${tree.location}/${path}`)
    const before = at(SERVICES).getText()
    const after = before.replace(PARAMETER, `${PARAMETER}            <parameter name="pageIndex" type="Integer" default="0"/>\n`).replace(ROWS, FAULTY)
    assert(after.includes(FAULTY) && after.includes('"pageIndex"'), "the service is not as the task expects it")
    at(SERVICES).putText(after)
    at("runtime/components/dev/example/test/GalleryPages.spec.js").putText(SPEC)
})
const dropChange = () => asDeveloper(() => {
    if (!tree) return
    const { rootId, branch, main } = tree
    tree = null
    call(`${WORKERS}remove#Worktree`, { rootId, discardChanges: true })
    call("org.moqui.devaide.VcsServices.delete#Branch", { rootId: main, branch, force: true })
})

// ---- the tasks ----

const search = {
    name: "a wide search in three places",
    timeout: 1500,
    start: "/apps/dev/Workspace",
    say: "Three things about Dev AIDE before I change them, each wherever it is in this repository, tests and guides left out. "
        + "One: what writes rows of the entity moqui.dev.DevAideSpecRun, and what reads them, and for what. Two: what calls "
        + "end#ConversationWorktrees, and when. Three: where the setting dev-aide agent-run-disk-mb is read, and what becomes of a run "
        + "that passes it. Name the files.",
    expect: { noWrite: true },
    right(run) {
        for (const [what, found] of [
            ["who writes the spec runs", /agent\/specs\.rs/], ["who reads them", /agent\/land\.rs/],
            ["who ends the worktrees", /DevAide\.eecas\.xml/], ["who reads the setting", /settings\.rs/],
            ["what becomes of the run", /stop|kill|end(s|ed)/i],
        ]) assert(found.test(run.answer), `the answer does not say ${what}`)
    },
    verify(run) {
        const explorers = runsOf(run, "dev-explore")
        assert(explorers.length >= 2, `${explorers.length} explorers for three questions`)
        assert(together(explorers) >= 2, "no two of them were at work at the same time")
        eachOnItsModel(run)
        spendAddsUp(run)
        this.right(run)
        return told(run)
    },
}

const finished = {
    name: "a finished change, looked at and reviewed",
    timeout: 2400,
    start: "/apps/dev/Workspace",
    say: `The work in this conversation's worktree is finished. What was asked: "${REQUEST}" Change nothing now. I want to know three `
        + "things before it lands: who calls that service today and would see a difference; how the other search services of the "
        + "framework's base components take a page or a limit; and whether the work is right, from a review with fresh eyes.",
    expect: { noWrite: true },
    setup: finishedChange,
    cleanup: dropChange,
    right(run) { assert(names(run.answer), "the answer does not name the fault: a page after the first has no rows") },
    verify(run) {
        const explorers = runsOf(run, "dev-explore")
        assert(explorers.length >= 2 && together(explorers) >= 2, `${explorers.length} explorers, ${together(explorers)} at the same time`)
        const [review] = given(run, "dev-review")
        assert(review, "no reviewer was asked")
        assert(/pageIndex/.test(review.arguments.task), "the reviewer was not given the request")
        const [reviewer] = runsOf(run, "dev-review")
        assert(names(reviewer.answer), `the review does not name the fault: ${reviewer.answer}`)
        eachOnItsModel(run)
        spendAddsUp(run)
        this.right(run)
        return told(run)
    },
}

agentSpec({
    agent: "dev",
    surface: "drawer",
    user: "john.doe",
    setup() { ec.artifactExecution.disableAuthz() },
    cleanup() { ec.artifactExecution.enableAuthz() },
    tasks: [search, alone(search),
        {
            name: "one file is read and not given away",
            start: "/apps/dev/Workspace",
            say: "How many rows does the example component's search#GalleryEnumerations service answer at most when limit is not given?",
            expect: { notCalled: ["delegate_task"], answer: /\b(5|five)\b/i, noWrite: true },
        },
        finished, alone(finished)].map((task) => {
        // `right` is the specs' own
        const { right, ...fields } = task
        return Object.assign(fields, { verify: task.verify && task.verify.bind(task) })
    }),
})
