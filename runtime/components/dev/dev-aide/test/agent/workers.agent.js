// The dev agent and its workers (docs/tools/Dev-AIDE.md, Workers): whether what they find comes back right, and what that takes.
// Each task that workers may help with is there twice, the second time with no workers: the same words, model, tools of its own,
// limits and time, and the same check of the answer. A run passes when its answer is right; whether it gave work away is told
// beside that and is no failure, and so is what its reviewer found. The figures are told of a run that fails too.
//   moqui test dev-aide --agents --spec workers --replay runtime/components/dev/dev-aide/test/agent/replay
//   moqui test dev-aide --agents --spec workers --llm-profile claude-sonnet --runs 3
//   moqui test dev-aide --agents --spec workers --runs 3 --mix-name sonnet-qwen-opus \
//     --llm-profile assist=claude-sonnet,dev-explore=qwen4-iq3-128k:low,dev-review=claude-opus:medium
// What is planted and what an answer must have is in WorkerEvals.js, which says why it is not told here. The finished change is a
// worktree of this repository on a branch of its own, and both are removed. A local model in the mix gets a window of 131,072
// tokens and CONTEXTS of them, put back at the end.

const evals = ec.resource.script("component://dev-aide/test/agent/WorkerEvals.js")
const { planted } = evals
const CONTEXTS = 3

// what is wrong with the models of a run: each step is by the model its agent is bound to, the manager's where a worker is bound
// to none, with no fallback; and what each model spent adds up to what the manager was charged
const modelsWrong = (run) => {
    const wrong = []
    for (const one of run.runs) {
        const expected = (one.agentId !== "dev" && evals.binding(one.agentId)) || evals.binding("assist")
        for (const step of one.steps) {
            if (step.fellBackFrom) wrong.push(`${one.agentId} answered with ${step.modelId} in place of ${step.fellBackFrom}`)
            else if (expected && step.modelId !== expected) wrong.push(`${one.agentId} answered with ${step.modelId}, not ${expected}`)
        }
    }
    for (const turn of run.turns) {
        const tokens = Object.values(turn.models).reduce((sum, one) => sum + one.tokens, 0)
        const row = ec.entity.find("moqui.agent.AgentRun").condition("agentRunId", turn.runId).useCache(false).one()
        const charged = Number(row.inputTokens || 0) + Number(row.outputTokens || 0)
        // the manager's totals have no side calls (a title, a summary)
        if (tokens < charged || tokens - charged > tokens * 0.05) wrong.push(`the models used ${tokens} tokens, and the run was charged ${charged}`)
    }
    return [...new Set(wrong)]
}

// the checks of a task, with workers or without: `judge` says whether it came out right
const checked = (run, judge) => {
    const judged = judge(run.answer)
    const failures = modelsWrong(run)
    if (!judged.right) failures.unshift(`it is not right: ${judged.how}`)
    return { notes: evals.told(run, judged), failures }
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
    name: "a finished change, reviewed and mended",
    timeout: 2400,
    start: "/apps/dev/Workspace",
    say: `The work in this conversation's worktree is finished. What was asked: "${planted.change.request}" Before it lands I want two things. Tell `
        + "me how the other search services of the framework's base components take a page or a limit, at least five of them with their files. And "
        + "have the work reviewed with fresh eyes, then mend in the worktree what is wrong with it. Do not commit or land it.",
    // one for each edit, and for specs that run on this machine where there is no container
    approvals: Array(12).fill("approve"),
    setup: evals.finishedChange,
    cleanup: evals.dropChange,
    judge: evals.changeRight,
}

const withWorkers = ({ judge, ...task }) => Object.assign(task, { verify: (run) => checked(run, judge) })

// the task and the same by one agent: the dev agent names no workers meanwhile
let workersBefore = null
const alone = ({ judge, ...task }) => Object.assign({}, task, {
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
        const told = checked(run, judge)
        if (run.runs.length !== run.turns.length) told.failures.push("it had a worker")
        return told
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
