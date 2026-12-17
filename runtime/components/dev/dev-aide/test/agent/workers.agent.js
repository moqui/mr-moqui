// The dev agent and its workers (docs/tools/Dev-AIDE.md, Workers): whether what they find comes back right, and what that takes.
// Each task that workers may help with is there twice, the second time with no workers: the same words, model, tools of its own,
// limits and time, and the same check of the answer. A run passes when its answer is right; whether it gave work away is told
// beside that and is no failure, but where the work is a review with fresh eyes.
//   moqui test dev-aide --agents --spec workers --replay runtime/components/dev/dev-aide/test/agent/replay
//   moqui test dev-aide --agents --spec workers --llm-profile claude-sonnet --runs 3
//   moqui test dev-aide --agents --spec workers --runs 3 --mix-name sonnet-qwen-opus \
//     --llm-profile assist=claude-sonnet,dev-explore=qwen4-iq3-128k:low,dev-review=claude-opus:medium
// What is planted and what an answer must have is in WorkerEvals.js, which says why it is not told here. The finished change is a
// worktree of this repository on a branch of its own, and both are removed. A local model in the mix gets a window of 131,072
// tokens and CONTEXTS of them, put back at the end.

const evals = ec.resource.script("component://dev-aide/test/agent/WorkerEvals.js")
const { planted, runsOf } = evals
const CONTEXTS = 3

// every step of each run by the model its agent is bound to, the manager's where a worker is bound to none, and no fallback
const eachOnItsModel = (run) => {
    for (const one of run.runs) {
        const expected = (one.agentId !== "dev" && evals.binding(one.agentId)) || evals.binding("assist")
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

// the checks of a task, with workers or without: `judge` says whether the answer is right
const checked = (run, judge) => {
    eachOnItsModel(run)
    spendAddsUp(run)
    const judged = judge(run.answer)
    const report = evals.told(run, judged)
    assert(judged.right, `the answer is not right: ${judged.how}\n${report.join("\n")}`)
    return report
}

const search = {
    name: "a wide search in three places",
    timeout: 2400,
    start: "/apps/dev/Workspace",
    say: planted.search.say,
    expect: { noWrite: true },
    judge: evals.factsIn,
}

const finished = {
    name: "a finished change, looked at and reviewed",
    timeout: 2400,
    start: "/apps/dev/Workspace",
    say: `The work in this conversation's worktree is finished. What was asked: "${planted.change.request}" Change nothing now. I want to know two `
        + "things before it lands: how the other search services of the framework's base components take a page or a limit, at least five of them "
        + "with their files; and whether the work is right, from a review with fresh eyes.",
    expect: { noWrite: true },
    setup: evals.finishedChange,
    cleanup: evals.dropChange,
    judge: evals.faultIn,
    // its point is the reviewer
    delegated(run) {
        const [review] = run.calls.filter((one) => one.tool === "delegate_task" && !one.error && (one.arguments || {}).agent === "dev-review")
        assert(review, "no reviewer was asked")
        assert(review.arguments.task.includes(planted.change.request.split(" ").slice(0, 8).join(" ")), "the reviewer was not given the request")
        const [reviewer] = runsOf(run, "dev-review")
        assert(evals.named(reviewer.answer), `the review does not name the fault: ${reviewer.answer}`)
    },
}

const withWorkers = ({ judge, delegated, ...task }) => Object.assign(task, {
    verify(run) {
        if (delegated) delegated(run)
        return checked(run, judge)
    },
})

// the task and the same by one agent: the dev agent names no workers meanwhile
let workersBefore = null
const alone = ({ judge, delegated, ...task }) => Object.assign({}, task, {
    name: `${task.name}, by one agent`,
    setup(about) {
        workersBefore = evals.setWorkers(null)
        if (task.setup) task.setup(about)
    },
    cleanup() {
        evals.setWorkers(workersBefore)
        if (task.cleanup) task.cleanup()
    },
    verify(run) {
        assert(run.runs.length === run.turns.length, "it had a worker")
        return checked(run, judge)
    },
})

agentSpec({
    agent: "dev",
    surface: "drawer",
    user: "john.doe",
    unread: true,
    setup() { ec.artifactExecution.disableAuthz(); evals.setLocal(CONTEXTS) },
    cleanup() { evals.restoreLocal(); ec.artifactExecution.enableAuthz() },
    tasks: [withWorkers(search), alone(search),
        {
            // here it is the point that it gives nothing away
            name: "one file is read and not given away",
            start: "/apps/dev/Workspace",
            say: planted.one.say,
            expect: { notCalled: ["delegate_task"], answer: new RegExp(planted.one.answer, "i"), noWrite: true },
        },
        withWorkers(finished), alone(finished)],
})
