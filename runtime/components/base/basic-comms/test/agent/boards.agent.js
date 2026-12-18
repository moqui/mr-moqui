// The evaluation tasks of Assist on a whiteboard (docs/ai/Assist.md "Whiteboards"): a process drawn from a text, and an
// addition to a drawn board that covers nothing of it. The checks read the board: the steps and the links that the text has,
// and nothing on anything else. Run with a model, or with the replies in replay/ and no model:
//   moqui test basic-comms --agents --spec boards --llm-profile claude-sonnet --runs 3
//   moqui test basic-comms --agents --spec boards --replay runtime/components/base/basic-comms/test/agent/replay
// Each task makes its own board in the notes of the user and removes it after.

// a page for each task: a board stays open a minute after it was drawn on, also when its page is gone
const DRAW = "AGENT_EVAL_BOARD_1", ADD = "AGENT_EVAL_BOARD_2"
const service_ = (name, parameters) => {
    const out = ec.service.sync().name(name).parameters(parameters).disableAuthz().call() || {}
    if (ec.message.hasError()) { const why = ec.message.errorsString; ec.message.clearErrors(); throw Error(name + ": " + why) }
    return out
}
// the harness sets up and checks with no user: the board is the one's the task runs as
const asUser = (work) => {
    ec.user.internalLoginUser("john.doe")
    const was = ec.artifactExecution.disableAuthz()
    try { return work() } finally { if (!was) ec.artifactExecution.enableAuthz(); ec.user.logoutUser() }
}
const boardOf = (scene) => ec.resource.script("component://framework/service/org/moqui/resource/WikiBoardDraw.js").board(scene)
const onBoard = (page) => boardOf(service_("org.moqui.resource.CollabServices.get#CollabBoard", { documentKey: "WikiPage:" + page }).scene)
// the page by a fixed id, so that the task's page can name it. What the run before drew is there for a minute after, so the
// board is cleared as it is now, and drawn on the same way
const makeBoard = (wikiPageId, drawing) => {
    const wikiSpaceId = service_("org.moqui.resource.WikiServices.ensure#UserNotesSpace", {}).wikiSpaceId
    const page = ec.entity.makeValue("moqui.resource.wiki.WikiPage")
    page.setFields({ wikiPageId, wikiSpaceId, pagePath: wikiPageId, createdByUserId: ec.user.userId }, true, null, null)
    page.createOrUpdate()
    service_("org.moqui.resource.WikiServices.update#WikiPage", { wikiPageId, wikiSpaceId, pageName: wikiPageId, wikiType: "excalidraw",
        pageText: JSON.stringify({ type: "excalidraw", version: 2, elements: [], appState: {}, files: {} }) })
    const put = (elementList) => elementList.length && service_("org.moqui.resource.CollabServices.edit#CollabBoard", { documentKey: "WikiPage:" + wikiPageId, elementList })
    put(onBoard(wikiPageId).live().map((e) => ({ ...e, isDeleted: true })))
    if (drawing) put(onBoard(wikiPageId).draw(drawing).elements)
    const left = onBoard(wikiPageId).live().filter((e) => e.type != "arrow" && !e.containerId).length
    assert(left == (drawing ? drawing.items.length + (drawing.frame ? 1 : 0) : 0), `the board begins with ${left} shapes`)
}
const removeBoard = (wikiPageId) => {
    try { service_("org.moqui.resource.WikiServices.delete#WikiPage", { wikiPageId, deleteAttachments: true }) } catch (e) { ec.logger.warn("The board of an agent evaluation was not removed: " + e.message) }
}
// what every drawing must hold: nothing on anything else, and no arrow loose at an end
const tidy = (board) => {
    const live = board.live(), over = board.overlaps(live.map((e) => e.id))
    assert(over.length == 0, "on each other: " + over.join("; "))
    const loose = live.filter((e) => e.type == "arrow" && !(e.startBinding && e.endBinding)).map((e) => e.id)
    assert(loose.length == 0, "arrows with nothing at an end: " + loose.join(", "))
    return live
}
const has = (live, board, pattern) => assert(live.some((e) => !e.containerId && pattern.test(board.textOf(e))), "no shape says " + pattern)

agentSpec({
    agent: "assist",
    surface: "drawer",
    user: "john.doe",
    tasks: [
        {
            name: "draw a process from a text",
            start: `/apps/BasicComms/Boards/Board?wikiPageId=${DRAW}`,
            say: "Draw how we handle a return on this board: The customer asks for a return. We check whether it is within 30 days. If it is not, we refuse. " +
                "If it is, we send a label, the customer ships the goods, we inspect them, and then we refund.",
            approvals: ["approve"],
            setup() { asUser(() => makeBoard(DRAW, null)) },
            cleanup() { asUser(() => removeBoard(DRAW)) },
            expect: {
                called: [{ tool: "run_tool", args: { name: "board_draw" } }],
                held: 1,
                maxWrongCalls: 1,
            },
            verify() {
                const board = asUser(() => onBoard(DRAW)), live = tidy(board)
                for (const pattern of [/return/i, /30 days/i, /refuse/i, /label/i, /inspect/i, /refund/i]) has(live, board, pattern)
                assert(live.filter((e) => e.type == "arrow").length >= 6, "fewer arrows than steps")
                assert(live.some((e) => e.type == "diamond"), "the decision is no diamond")
            },
        },
        {
            name: "add to a drawn board without covering it",
            start: `/apps/BasicComms/Boards/Board?wikiPageId=${ADD}`,
            say: "Add two sticky notes with open questions next to what is there: who inspects the goods, and who pays the postage. Join the first one to the inspection step.",
            approvals: ["approve"],
            setup() {
                asUser(() => makeBoard(ADD, { frame: "Returns", items: [{ id: "ask", text: "Customer asks" }, { id: "label", text: "Send a label" }, { id: "inspect", text: "Inspect the goods" },
                    { id: "refund", text: "Refund" }], links: [{ from: "ask", to: "label" }, { from: "label", to: "inspect" }, { from: "inspect", to: "refund" }] }))
            },
            cleanup() { asUser(() => removeBoard(ADD)) },
            expect: {
                called: [{ tool: "run_tool", args: { name: "board_read" } }, { tool: "run_tool", args: { name: "board_draw" } }],
                held: 1,
                maxWrongCalls: 1,
            },
            verify() {
                const board = asUser(() => onBoard(ADD)), live = tidy(board)
                for (const pattern of [/who inspects/i, /postage/i, /^Customer asks$/, /^Refund$/]) has(live, board, pattern)
                // by their words: a shape drawn again has another id
                const joins = (e, pattern) => [e.startBinding, e.endBinding].some((b) => pattern.test(board.textOf(board.get(b.elementId))))
                assert(live.some((e) => e.type == "arrow" && joins(e, /^Inspect the goods$/) && joins(e, /who inspects/i)), "no line from the question to the step")
            },
        },
    ],
})
