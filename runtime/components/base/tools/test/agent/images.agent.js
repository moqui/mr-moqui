// Pictures to the Assist agent (docs/ai/Assist.md, Images), opt-in: no recording has them and no baseline names them, and
// a model not known to see skips them. With a model that sees, and for the second task one with a small window and thinking:
//   moqui test tools --agents --spec images --llm-profile claude-sonnet
//   moqui test tools --agents --spec images --llm-profile claude-sonnet-64k --reasoning medium
// The pictures are in images/: a small delivery note, and three large sheets of about 4,800 tokens each on Claude.

const picture = (name) => `component://tools/test/agent/images/${name}.png`
const sheets = (...numbers) => numbers.map((number) => picture(`stock-sheet-${number}`))
const rows = (entityName, field, value) => ec.entity.find(entityName).condition(field, value).list()

agentSpec({
    agent: "assist",
    surface: "drawer",
    user: "john.doe",
    setup() { ec.artifactExecution.disableAuthz() },
    cleanup() { ec.artifactExecution.enableAuthz() },
    tasks: [
        {
            name: "read an attached picture",
            start: "/apps/system/Home",
            say: "From the attached delivery note: its number, the quantity and shelf of the glass jars, the driver and the weight.",
            attach: picture("delivery-note"),
            expect: {
                answer: [/48213/, /\b230\b/, /D-02/, /Marta Quill/i, /87\.4/],
                noWrite: true,
            },
        },
        {
            // nine large pictures pass a 64k window: its compaction leaves out the older ones, with the thinking after them,
            // and the conversation goes on
            name: "go on after a compaction leaves pictures out",
            start: "/apps/system/Home",
            turns: [
                { say: "Here are three stock sheets. Give the code word and the count of each.", attach: sheets(1, 2, 3),
                    expect: { answer: [/MAPLE/i, /\b318\b/, /WILLOW/i, /\b742\b/, /CEDAR/i, /\b95\b/] } },
                { say: "The sheets again, in another order. Think it through: is any count different from before? List them in this order.",
                    attach: sheets(2, 3, 1), expect: { answer: [/\b742\b/, /\b95\b/, /\b318\b/] } },
                { say: "And once more. Which code word has the largest count, and what do the three counts add up to?",
                    attach: sheets(3, 1, 2), expect: { answer: [/WILLOW/i, /1[,.]?155/] } },
                { say: "Without the pictures: what is the largest count less the smallest?", expect: { answer: /\b647\b/ } },
            ],
            expect: { noWrite: true },
            verify(run) {
                const runIds = run.turns.map((turn) => turn.runId)
                const calls = runIds.flatMap((runId) => [...rows("moqui.llm.LlmCall", "agentRunId", runId)])
                const refused = calls.filter((call) => Number(call.httpStatus) === 400).map((call) => call.errorText)
                assert(!refused.length, `the provider refused a call: ${refused.join("; ")}`)
                // a model with a large window leaves nothing out
                if (!calls.some((call) => /-64k$/.test(call.modelId))) return
                assert(run.turns.some((turn) => turn.compactions > 0), "the window was not compacted")
                const conversationId = rows("moqui.agent.AgentRun", "agentRunId", runIds[0])[0].conversationId
                const left = [...rows("moqui.agent.AgentMessage", "conversationId", conversationId)]
                    .filter((message) => String(message.metadataJson || "").includes("imagesLeftOut"))
                assert(left.length > 0, "the compaction left no picture out")
            },
        },
    ],
})
