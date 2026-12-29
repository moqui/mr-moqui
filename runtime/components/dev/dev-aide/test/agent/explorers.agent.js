// One, two and three explorers at once on the built-in model (docs/tools/Dev-AIDE.md, Workers), each reading enough to pass
// 30,000 tokens: what they are measured by, and not whether they are right. Live only, on a model of the built-in engine.
//   RUST_LOG=debug moqui test dev-aide --agents --spec explorers --llm-profile qwen4-iq3-128k --reasoning low
// The setup gives that model a context of 131,072 tokens and CONTEXTS of them on the GPUs: one for each agent at work at once,
// where a manager that waits for its workers needs none. What the model's plan makes of it is in the log as it loads ("contexts"),
// and at RUST_LOG=debug a line for each conversation that is parked and resumed ("qwen4: parked", "qwen4: resumed").
// Each task tells, in its notes: for each explorer its tokens, its longest prompt, its tokens a second while it wrote, its longest
// wait for a first token and how much of its first prompt it shared with another conversation's; and the tokens a second of all.

const evals = ec.resource.script("component://dev-aide/test/agent/WorkerEvals.js")
const { number, callsOf, setWorkers } = evals
const CONTEXTS = 3

const FILES = [
    "crates/moqui-llm/src/run/step.rs",
    "crates/moqui-llm/src/approval/mod.rs, and then crates/moqui-llm/src/approval/auto.rs",
    "crates/moqui-llm/src/tools/discover.rs, and then crates/moqui-llm/src/tools/lazy.rs",
]
const question = (files) => `Read all of ${files} in this repository, from the first line to the last, in parts of 400 lines, and say in at most `
    + "ten lines what its main parts are, each with the line it begins at, and which function is the longest."

const PASSED = 30000
const NAMES = ["one explorer", "two explorers at once", "three explorers at once"]
const rate = (tokens, ms) => (ms > 0 ? (tokens * 1000 / ms).toFixed(1) : "-")

const measured = (run, agentId, files) => {
    const readers = run.runs.filter((one) => one.agentId === agentId)
    assert(readers.length === files, `${readers.length} runs of ${agentId}, not ${files}`)
    const lines = []
    let wrote = 0
    readers.forEach((one, at) => {
        const calls = callsOf(one.runId)
        const sum = (field) => calls.reduce((total, row) => total + number(row[field]), 0)
        const longest = Math.max(...calls.map((row) => number(row.inputTokens)))
        const writing = calls.reduce((total, row) => total + number(row.durationMs) - number(row.firstTokenMs), 0)
        wrote += sum("outputTokens")
        lines.push(`${agentId} ${at + 1}: ${calls.length} calls in ${Math.round((one.ended - one.started) / 1000)} s; longest prompt ${longest} tokens; `
            + `${sum("inputTokens")} read (${sum("cachedInputTokens")} kept from before), ${sum("outputTokens")} written at ${rate(sum("outputTokens"), writing)} a second; `
            + `longest wait for a first token ${Math.max(...calls.map((row) => number(row.firstTokenMs)))} ms; `
            + `${number(calls[0] && calls[0].cachedInputTokens)} of the first prompt shared`)
        assert(longest >= PASSED, `${agentId} ${at + 1} read ${longest} tokens at most, not ${PASSED}`)
    })
    const from = Math.min(...readers.map((one) => one.started)), to = Math.max(...readers.map((one) => one.ended))
    lines.push(`all: ${rate(wrote, to - from)} tokens written a second over ${Math.round((to - from) / 1000)} s`)
    return lines
}

let workersBefore = null

agentSpec({
    agent: "dev",
    surface: "drawer",
    user: "john.doe",
    timeout: 3600,
    setup() {
        ec.artifactExecution.disableAuthz()
        assert(evals.setLocal(CONTEXTS).length, "none of the bound models is the built-in engine's (LOCAL in WorkerEvals.js)")
    },
    cleanup() { evals.restoreLocal(); ec.artifactExecution.enableAuthz() },
    tasks: NAMES.map((name, at) => ({
        name,
        start: "/apps/dev/Workspace",
        say: `Give each of these questions to a dev-explore worker of its own, ${at ? "all in one reply so that they work at the same time, " : ""}`
            + `in these words, and then tell me what they found.\n${FILES.slice(0, at + 1).map((files, n) => `${n + 1}. ${question(files)}`).join("\n")}`,
        verify: (run) => measured(run, "dev-explore", at + 1),
    })).concat([{
        name: "the same three by one agent",
        start: "/apps/dev/Workspace",
        say: `Answer these three, one after the other.\n${FILES.map((files, n) => `${n + 1}. ${question(files)}`).join("\n")}`,
        setup() { workersBefore = setWorkers(null) },
        cleanup() { setWorkers(workersBefore) },
        verify: (run) => measured(run, "dev", 1),
    }]),
})
