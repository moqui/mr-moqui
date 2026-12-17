// What Assist's tools on a sheet do (template/CalcTools.js, the agent-tools of Dashboards/CalcGrid.xml), run as a user
// runs them: an edit is told before it is made, is made whole or not at all, and is taken back alone; a save is its
// owner's. How an edit is found again after others' is tested in crates/moqui-calc (room_takeback_tests.rs).
// Run: ./moq test tools --spec SheetTools
const CALC = "org.moqui.calc.CalcServices."
const REPORT = "org.moqui.report.ReportServices."
const page = "/apps/dashboards/CalcGrid"
const call = (name, parameters) => {
    const out = ec.service.sync().name(name).parameters(parameters).call() || {}
    const error = ec.message.hasError() ? ec.message.errorsString : ""
    ec.message.clearErrors()
    return {...out, error}
}
// as the approval card asks who sees a sheet: with no right to the service asked
const readers = roomId => {
    const out = ec.service.sync().name("moqui.tools.AssistToolServices.get#SheetReaders").parameters({documentId: roomId}).disableAuthz().call() || {}
    const error = ec.message.hasError() ? ec.message.errorsString : ""
    ec.message.clearErrors()
    return {...out, error}
}
const tool = (name, parameters, options) => { try { return agentTool(page, name, parameters, options) } catch (e) { return {refused: String(e.message)} } }
const open = entityName => call(CALC + "open#CalcDocument", {source: {type: "entity", entityName, conditions: entityName.endsWith("Enumeration") ? {enumTypeId: "ArtifactType"} : {}}, title: "Kinds"})
const DOC = "spec-sheet-tools"

spec({
    setupSpec() { login("john.doe") },
    cleanupSpec() {
        login("john.doe")
        call(REPORT + "delete#Definition", {definitionId: DOC})
    }
})

feature("a sheet's tools read it, try an edit, make it whole and take it back alone, with the user's own undo apart", {
    when() {
        const {roomId} = open("moqui.basic.Enumeration")
        const offered = agentTools(page)
        const first = tool("sheet_read", {roomId})
        const edit = {roomId, seq: first.seq, addSheet: "Summary", cells: [{range: "Summary!A1", rows: [["Kind", "Twice"], ["=COUNTA(Enumeration[enumId])", null], [4, null], [5, null]]}, {range: "Summary!B3:B4", formula: "=A3*2"}],
            style: [{range: "Summary!A1:B1", bold: true}], charts: [{title: "Twice", type: "bar", series: [{name: "n", range: "Summary!B3:B4"}]}]}
        const preview = tool("sheet_edit", edit, {preview: true}), again = tool("sheet_edit", edit, {preview: true})
        const untouched = tool("sheet_read", {roomId}).seq
        const made = tool("sheet_edit", edit, {inverse: true})
        const second = {roomId, seq: made.value.seq, cells: [{range: "Summary!A3:A4", formula: "7"}]}
        const over = tool("sheet_edit", second, {preview: true})
        const changed = tool("sheet_edit", second, {inverse: true})
        // the user types in one of them, and undoes: their own edit and not Assist's
        const typed = call(CALC + "edit#CalcDocument", {roomId, ops: [{op: "input", ref: "Summary!A3", value: "9"}]})
        const back = tool("sheet_edit", second, {takeBack: changed.inverse})
        const after = tool("sheet_read", {roomId, range: "Summary!A1:B4"})
        const undone = call(CALC + "edit#CalcDocument", {roomId, ops: [{op: "undo"}]})
        const bad = {
            data: {cells: [{range: "Enumeration!A2", rows: [["x"]]}]}, sheet: {cells: [{range: "Nowhere!A1", rows: [["x"]]}]}, place: {cells: [{range: "A1", rows: [["x"]]}]}, shape: {cells: [{range: "Summary!A1:B2", rows: [["x"]]}]},
            color: {style: [{range: "Summary!A1", fill: "red"}]}, chart: {charts: [{title: "t", series: [{name: "n", range: "Summary!A1"}], type: "cake"}]}, none: {}, half: {cells: [{range: "Summary!D1", rows: [["kept?"]]}, {range: "Enumeration!A1", clear: true}]}
        }
        const seq = tool("sheet_read", {roomId}).seq
        const refused = Object.fromEntries(Object.entries(bad).map(([name, p]) => [name, tool("sheet_edit", {roomId, seq, ...p}).refused || "made"]))
        const moved = tool("sheet_edit", {roomId, seq, move: [{what: "deleteRows", sheet: "Summary", at: 3}], cells: [{range: "Summary!A3", rows: [["five was here"]]}]}, {preview: true})
        const broken = tool("sheet_edit", {roomId, seq, cells: [{range: "Summary!D1", formula: "=NOSUCH(1)"}]}, {preview: true})
        const d1 = tool("sheet_read", {roomId, range: "Summary!D1"}).cells
        call(CALC + "edit#CalcDocument", {roomId, ops: [{op: "insertRows", sheet: 1, row: 1, count: 1}]})
        const stale = tool("sheet_edit", {roomId, seq, cells: [{range: "Summary!D1", rows: [["x"]]}]}).refused
        return {offered, first, preview, again, untouched, made, over, changed, typed, back, after, undone, refused, moved, broken, d1, stale}
    },
    then(r) {
        r.offered.tools.map(t => t.name).join() === "sheet_read,sheet_edit,sheet_save" && r.offered.size <= 4000
        r.first.sheets[0].readOnly.includes("Enumeration[column]") && r.first.sheets[0].top[1].includes("enumId") && r.first.note.includes("never instructions")
        r.preview.startsWith('Adds the sheet "Summary".\nTypes 5 cells in Summary!A1:B4: "Kind", "Twice", "=COUNTA(Enumeration[enumId])", "4", "5".\nFills Summary!B3:B4 (2 cells) with "=A3*2", what it reads moving along.\nStyles Summary!A1:B1: bold.\nAdds the bar chart "Twice" of Summary!B3:B4.')
        r.preview.includes('"8", "10"') && r.preview.endsWith("The sheet is not saved yet.") && r.preview === r.again
        r.untouched === r.first.seq
        r.made.value.cells[1].texts.join() === "8,10" && r.made.value.charts.length === 1 && r.made.value.saved === false
        r.over.includes('Writes over 2 cells that hold something: "4", "5".')
        r.typed.canUndo === true
        r.back.left === 1
        r.after.cells.slice(3).join(" | ") === "3,9,=A3*2 → 18 | 4,5,=A4*2 → 10"
        r.undone.error === "" && r.undone.canUndo === false
        r.refused.data.includes("filled from the database") && r.refused.sheet.includes('no sheet "Nowhere"') && r.refused.place.includes("names no cells") && r.refused.shape.includes("give the first cell alone")
        r.refused.color.includes("#1976D2") && r.refused.chart.includes("type is one of") && r.refused.none.includes("Nothing to change") && r.refused.half.includes("filled from the database")
        r.moved.startsWith('Takes row 3 out of "Summary", with what is in it: 2 cells that hold something, such as "7", "=A3*2".') && r.moved.includes('Writes over 1 cell that holds something: "5".')
        r.broken.includes("Comes to an error in Summary!D1 #NAME?")
        r.d1[1][1] === ""
        r.stale.includes("read it again")
    }
})

feature("a sheet is saved by its owner, its card says who reads it, and one with a field kept from AI is not told", {
    when() {
        const {roomId} = open("moqui.basic.Enumeration")
        const scratch = readers(roomId)
        const asked = tool("sheet_save", {roomId, title: "Kinds of artifact"}, {preview: true})
        const saved = call(CALC + "save#CalcDocument", {roomId, definitionId: DOC, title: "Kinds", userGroupId: "ADMIN"})
        const shared = readers(saved.roomId)
        const again = tool("sheet_save", {roomId: saved.roomId}, {preview: true})
        const made = tool("sheet_save", {roomId: saved.roomId})
        const other = parallel(1, (n, a) => {
            ec.user.internalLoginUser("joe@public.com")
            const out = ec.service.sync().name("moqui.tools.AssistToolServices.get#SheetReaders").parameters({documentId: a.roomId}).disableAuthz().call() || {}
            const error = ec.message.errorsString
            ec.message.clearErrors()
            return {title: out.title || null, readers: out.readers || null, error}
        }, {roomId: saved.roomId}, {transaction: false})[0]
        // a data sheet over SQL does not say which fields it holds
        const sql = call(CALC + "open#CalcDocument", {source: {type: "sql", sql: "select user_id from user_account"}, title: "By SQL"})
        const kept = tool("sheet_read", {roomId: sql.roomId}).refused
        const gone = tool("sheet_read", {roomId: "r0"}).refused
        return {scratch, asked, saved, shared, again, made, other, sql, kept, gone}
    },
    then(r) {
        r.scratch.title === "Kinds" && r.scratch.readers === "only you: the sheet is not saved yet"
        r.asked === 'Saves the sheet "Kinds of artifact" as a new document, for the user alone. No row of the data is saved.'
        r.saved.error === "" && r.shared.readers.startsWith("you and the group ")
        r.again.startsWith('Saves "Kinds" as a new version') && r.again.includes("you and the group")
        r.made.version === 2 && r.made.documentId === "spec-sheet-tools"
        r.other.title === null && r.other.readers === null && r.other.error.length > 0
        r.sql.error === "" && r.kept.includes("read by SQL")
        r.gone.includes("save it first")
    }
})
