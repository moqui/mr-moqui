// The evaluation tasks of Assist on a sheet and on a dashboard (docs/ai/Assist.md "Sheets and data grids", "Dashboards"): a
// column filled by a formula, and a panel added that answers a question. The checks read the sheet and the definition.
// Run with a model, or with the replies in replay/documents and no model:
//   moqui test tools --agents --spec documents --llm-profile claude-sonnet --runs 3
//   moqui test tools --agents --spec documents --replay runtime/components/base/tools/test/agent/replay
// Each task makes its own document as the user and deletes it after.

const SHEET = "agent-eval-sheet", BOARD = "agent-eval-board"
const CALC = "org.moqui.calc.CalcServices.", REPORT = "org.moqui.report.ReportServices."
const service_ = (name, parameters) => {
    const out = ec.service.sync().name(name).parameters(parameters).call() || {}
    if (ec.message.hasError()) { const why = ec.message.errorsString; ec.message.clearErrors(); throw Error(name + ": " + why) }
    return out
}
// the harness sets up and checks with no user: the document is the one's the task runs as
const asUser = (work) => {
    ec.user.internalLoginUser("john.doe")
    try { return work() } finally { ec.user.logoutUser() }
}
const remove = (definitionId) => asUser(() => { try { service_(REPORT + "delete#Definition", { definitionId }) } catch (e) { ec.logger.warn("The document of an agent evaluation was not removed: " + e.message) } })
// five lines of goods, with a header and a number format, beside a data sheet
const GOODS = [["Goods", "Quantity", "Price", "Line total"], ["Pump", "4", "125"], ["Valve", "12", "18.5"], ["Hose", "30", "6.4"], ["Filter", "8", "22"], ["Gauge", "5", "41.2"]]
const TOTALS = [500, 222, 192, 176, 206]

agentSpec({
    agent: "assist",
    surface: "drawer",
    user: "john.doe",
    tasks: [
        {
            name: "fill a column by a formula",
            start: `/apps/dashboards/CalcGrid?definitionId=${SHEET}`,
            say: "On the Goods sheet, fill the Line total column for every line as quantity times price, and put the sum of the column below it in bold.",
            approvals: ["approve"],
            setup() {
                asUser(() => {
                    const room = service_(CALC + "open#CalcDocument", { source: { type: "entity", entityName: "moqui.basic.EnumerationType", conditions: { enumTypeId: "ArtifactType" } }, title: "Goods" })
                    service_(CALC + "edit#CalcDocument", { roomId: room.roomId, allOrNone: true, ops: [{ op: "addSheet" }, { op: "renameSheet", sheet: 1, name: "Goods" },
                        { op: "paste", ref: "Goods!A1", rows: GOODS }, { op: "style", ref: "Goods!A1:D1", path: "font.b", value: "true" }] })
                    service_(CALC + "save#CalcDocument", { roomId: room.roomId, definitionId: SHEET, title: "Goods" })
                })
            },
            cleanup() { remove(SHEET) },
            expect: {
                called: [{ tool: "run_tool", args: { name: "sheet_edit" } }],
                held: 1,
                maxWrongCalls: 1,
            },
            verify() {
                asUser(() => {
                    const room = service_(CALC + "open#CalcDocument", { definitionId: SHEET })
                    const [cells] = service_(CALC + "get#CalcRanges", { roomId: room.roomId, ranges: ["Goods!A1:D7"] }).ranges
                    const column = cells.contents.map((row) => String(row[3])), number = (text) => Number(String(text).replace(/[^0-9.-]/g, ""))
                    TOTALS.forEach((total, i) => {
                        assert(column[i + 1].startsWith("="), `D${i + 2} is no formula: ${column[i + 1]}`)
                        assert(Math.abs(number(cells.texts[i + 1][3]) - total) < 0.01, `D${i + 2} comes to ${cells.texts[i + 1][3]}, not ${total}`)
                    })
                    assert(/SUM/i.test(column[6]) && Math.abs(number(cells.texts[6][3]) - 1296) < 0.01, `the sum is ${column[6]}, ${cells.texts[6][3]}`)
                    assert(cells.contents.slice(1, 6).every((row, i) => row.slice(0, 3).join() === GOODS[i + 1].join()), "the goods were changed")
                })
            },
        },
        {
            name: "add a panel that answers a question",
            start: `/apps/dashboards/Dashboard?definitionId=${BOARD}`,
            say: "Add a panel to this dashboard that shows how many errors each service logged, as bars, above the notes.",
            approvals: ["approve"],
            setup() {
                asUser(() => service_(REPORT + "save#Definition", { definition: { id: BOARD, type: "dashboard", title: "Operations", body: {
                    panels: { notes: { title: "Notes", visualization: "text", text: "Call the owner of a service before you restart it." } },
                    layout: { type: "autoGrid", items: [{ panelId: "notes" }] } } } }))
            },
            cleanup() { remove(BOARD) },
            expect: {
                called: [{ tool: "run_tool", args: { name: "dashboard_read" } }, { tool: "run_tool", args: { name: "dashboard_change" } }],
                held: 1,
                maxWrongCalls: 1,
            },
            verify() {
                const body = asUser(() => service_(REPORT + "get#Definition", { definitionId: BOARD })).definition.body
                const [id, panel] = Object.entries(body.panels).find(([key]) => key !== "notes") || []
                assert(!!panel, "no panel was added")
                const query = panel.queries[0], text = JSON.stringify(query)
                assert(query.datasetId === "otel_logs", "it reads " + query.datasetId)
                assert(/"field":"service\.name"/.test(text), "it is not by service: " + text)
                assert(/error/i.test(text) && query.filters && query.filters.length > 0, "it is not of the errors alone: " + text)
                assert(panel.visualization === "bar", "it is shown as " + panel.visualization)
                assert(body.layout.items.map((item) => item.panelId || item).join() === id + ",notes", "it is not above the notes")
            },
        },
    ],
})
