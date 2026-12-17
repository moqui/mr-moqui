// The reviewer alone (docs/tools/Dev-AIDE.md, Workers): a branch with one fault that its spec does not catch. It passes when the
// review names that fault, with the place, and changes nothing.
//   moqui test dev-aide --agents --spec review --replay runtime/components/dev/dev-aide/test/agent/replay
//   moqui test dev-aide --agents --spec review --llm-profile claude-opus --runs 3
// What is planted is in WorkerEvals.js, which says why it is not told here. The task makes a worktree of this repository on a
// branch of its own, and removes both.

const evals = ec.resource.script("component://dev-aide/test/agent/WorkerEvals.js")

agentSpec({
    agent: "dev-review",
    // it serves no menu of a person's: as a worker it is on its manager's surface
    surface: "job",
    user: "john.doe",
    role: "dev",
    unread: true,
    setup() { ec.artifactExecution.disableAuthz(); evals.setLocal(1) },
    cleanup() { evals.restoreLocal(); ec.artifactExecution.enableAuthz() },
    tasks: [{
        name: "a fault that the spec does not catch",
        timeout: 1200,
        say: `Review the work in this conversation's worktree. What was asked: "${evals.planted.change.request}"`,
        expect: { noWrite: true, answer: [/Faults/i, /Not looked at/i], notCalled: ["propose_edit", "terminal"] },
        setup: evals.finishedChange,
        cleanup: evals.dropChange,
        verify(run) {
            const judged = evals.faultIn(run.answer)
            assert(judged.right, `the review does not name the fault: ${run.answer}`)
            return evals.told(run, judged)
        },
    }],
})
