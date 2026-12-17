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
        // what an edit breaks on another sheet, what stays a text, and a cell the user changed after it was read
        call(CALC + "edit#CalcDocument", {roomId, ops: [{op: "addSheet"}, {op: "renameSheet", sheet: 2, name: "Report"}, {op: "input", ref: "Report!A1", value: "=1/Summary!E1"}, {op: "input", ref: "Summary!E1", value: "4"}]})
        const read = tool("sheet_read", {roomId}).seq
        const zero = {roomId, seq: read, cells: [{range: "Summary!E1", rows: [[0, "1,5"]]}]}
        const told = {card: tool("sheet_edit", zero, {preview: true}), answer: tool("sheet_edit", zero)}
        call(CALC + "edit#CalcDocument", {roomId, ops: [{op: "input", ref: "Summary!E2", value: "mine"}]})
        const over2 = {roomId, seq: tool("sheet_read", {roomId}).seq - 1, cells: [{range: "Summary!E1:E2", formula: "1"}]}
        const theirs = [tool("sheet_edit", over2, {preview: true}).refused, tool("sheet_edit", over2).refused]
        const now = {roomId, seq: tool("sheet_read", {roomId}).seq}, more = [
            {cells: [{range: "Summary!F1", rows: [["Total", null, "=1+1"]]}, {range: "Summary!F2", clear: true}], style: [{range: "Summary!F1:H1", bold: true, fill: "#FFF3C4"}], charts: [{title: "Totals", type: "bar", series: [{name: "Total", range: "Summary!H1:H2"}]}], move: [{what: "insertRows", sheet: "Summary", at: "9", count: 2}], addSheet: "Next"},
            {cells: [{range: "Summary!F1", rows: [Array.from({length: 30}, (_, i) => i)]}], style: [{range: "Summary!F1", italic: true}]}, {cells: [{range: "Summary!F1", rows: [["Long ".repeat(20)]]}]}, {charts: [{title: "Long ".repeat(20), series: [{range: "Summary!H1:H2"}]}]}
        ].map(p => tool("sheet_edit", {...now, ...p}, {untold: true}).join())
        return {more, told, theirs, offered, first, preview, again, untouched, made, over, changed, typed, back, after, undone, refused, moved, broken, d1, stale}
    },
    then(r) {
        r.offered.tools.map(t => t.name).join() === "sheet_read,sheet_edit,sheet_save" && r.offered.size <= 4000
        r.first.sheets[0].readOnly.includes("Enumeration[column]") && r.first.sheets[0].top[1].includes("enumId") && r.first.note.includes("never instructions")
        r.preview.startsWith('Adds the sheet "Summary".\nTypes 5 cells in Summary!A1:B4: "Kind", "Twice", "=COUNTA(Enumeration[enumId])", empty, "4", empty, "5", empty.\nFills Summary!B3:B4 (2 cells) with "=A3*2", what it reads moving along.\nStyles Summary!A1:B1: bold.\nAdds the bar chart "Twice" of Summary!B3:B4.')
        r.preview.includes('"8", "10"') && r.preview.endsWith("The sheet is not saved yet.") && r.preview === r.again
        r.untouched === r.first.seq
        // an ordinary edit is told whole; many cells, and a text or a title that is cut, are not
        r.more.join(" | ") === " | cells | cells | charts"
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
        r.told.card.includes("Comes to an error in Report!A1 #DIV/0!.") && r.told.card.includes('Kept as a text, not a number or a date: "1,5".')
        r.told.answer.errors.join() === "Report!A1 #DIV/0!" && r.told.answer.texts.includes("1,5")
        r.theirs.every(text => String(text).includes("Summary!E2 was changed since the sheet was read"))
    }
})

feature("a sheet is saved by its owner, its card says who reads it, and one with a field kept from AI is not told", {
    when() {
        const {roomId} = open("moqui.basic.Enumeration")
        const scratch = readers(roomId)
        const asked = tool("sheet_save", {roomId, title: "Kinds of artifact"}, {preview: true})
        const more = ["Kinds of artifact", "Long ".repeat(30)].map(title => tool("sheet_save", {roomId, title}, {untold: true}).join())
        const saved = call(CALC + "save#CalcDocument", {roomId, definitionId: DOC, title: "Kinds", userGroupId: "ADMIN"})
        const shared = readers(saved.roomId)
        const stored = () => call(REPORT + "get#Definition", {definitionId: DOC}).definition
        call(REPORT + "save#Definition", {definition: {...stored(), body: {...stored().body, folder: "Goods"}}})
        call(CALC + "close#CalcDocument", {roomId: saved.roomId})
        call(CALC + "open#CalcDocument", {definitionId: DOC})
        const again = tool("sheet_save", {roomId: saved.roomId}, {preview: true})
        const made = tool("sheet_save", {roomId: saved.roomId})
        const kept1 = stored()
        call(CALC + "save#CalcDocument", {roomId: saved.roomId, makePrivate: true})
        const kept2 = stored()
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
        return {more, scratch, asked, saved, shared, again, made, kept1, kept2, other, sql, kept, gone}
    },
    then(r) {
        r.more.join(" | ") === " | title"
        r.scratch.title === "an unsaved sheet" && r.scratch.readers === "only you: the sheet is not saved yet"
        r.asked === 'Saves the sheet "Kinds of artifact" as a new document, for the user alone. No row of the data is saved.'
        r.saved.error === "" && r.shared.readers.startsWith("you and the group ")
        r.again.startsWith('Saves "Kinds" as a new version') && r.again.includes("you and the group")
        r.made.version === 3 && r.made.documentId === "spec-sheet-tools"
        // what the card says of the readers stays so: the group and the folder are kept until someone says otherwise
        r.kept1.userGroupId === "ADMIN" && r.kept1.body.folder === "Goods" && r.kept1.body.dataSheets.length === 1
        r.kept2.version === 4 && !r.kept2.userGroupId && r.kept2.body.folder === "Goods"
        r.other.title === null && r.other.readers === null && r.other.error.length > 0
        r.sql.error === "" && r.kept.includes("read by SQL")
        r.gone.includes("save it first")
    }
})

feature("a change is taken back after everyone closed the saved sheet, and after it was saved", {
    when() {
        const {roomId} = open("moqui.basic.Enumeration")
        const saved = call(CALC + "save#CalcDocument", {roomId, definitionId: DOC + "-2", title: "Closed"})
        const seq = tool("sheet_read", {roomId: saved.roomId}).seq
        const edit = {roomId: saved.roomId, seq, addSheet: "Notes", cells: [{range: "Notes!A1", rows: [["by Assist"]]}]}
        const first = tool("sheet_edit", edit, {inverse: true})
        const next = {roomId: saved.roomId, seq: first.value.seq, cells: [{range: "Notes!A1", rows: [["again"]]}]}
        const second = tool("sheet_edit", next, {inverse: true})
        call(CALC + "save#CalcDocument", {roomId: saved.roomId})
        call(CALC + "close#CalcDocument", {roomId: saved.roomId})
        const back = tool("sheet_edit", next, {takeBack: second.inverse})
        const read = tool("sheet_read", {roomId: saved.roomId, range: "Notes!A1"}).cells
        // one that was never saved is gone with its page, and says so
        const scratch = open("moqui.basic.Enumeration").roomId
        const lost = {roomId: scratch, seq: tool("sheet_read", {roomId: scratch}).seq, addSheet: "Notes"}
        const made = tool("sheet_edit", lost, {inverse: true})
        call(CALC + "close#CalcDocument", {roomId: scratch})
        const gone = tool("sheet_edit", lost, {takeBack: made.inverse})
        call(REPORT + "delete#Definition", {definitionId: DOC + "-2"})
        return {back, read, gone}
    },
    then(r) {
        r.back.undone === true && r.back.left === 0
        r.read[1][1] === "by Assist"
        r.gone.refused.includes("closed or saved as a document since")
    }
})

feature("an edit that no server can take is refused to Assist, and the sheet answers at once after", {
    when() {
        const {roomId} = open("moqui.basic.Enumeration")
        const edit = ops => call(CALC + "edit#CalcDocument", {roomId, ops})
        edit([{op: "addSheet"}, {op: "renameSheet", sheet: 1, name: "Sums"}, {op: "input", ref: "Sums!A1", value: "1"}, {op: "input", ref: "Sums!B1", value: "=A1*2"}])
        const seq = tool("sheet_read", {roomId}).seq
        const tried = formula => tool("sheet_edit", {roomId, seq, cells: [{range: "Sums!C1", formula}]}, {preview: true})
        // these two the engine stops by itself, in their cells
        const heavy = ["=FACT(1E18)", "=ROWS(EXPAND(1,1048576,16384))"].map(tried)
        // this one its process is ended for
        const many = tool("sheet_edit", {roomId, seq, cells: [{range: "Sums!C1:C40000", formula: "=SUMPRODUCT(A:A*(A:A>ROW()))"}]}, {preview: true}).refused
        edit([{op: "input", ref: "Sums!A1", value: "6"}])
        return {heavy, many, b1: call(CALC + "get#CalcRanges", {roomId, ranges: ["Sums!B1"]}).ranges[0].texts[0][0]}
    },
    then(r) {
        r.heavy[0].includes("Comes to an error in Sums!C1 #NUM!") && r.heavy[1].includes("Sums!C1 #ERROR!")
        r.many.includes("too long, or too much memory, to calculate")
        r.b1 === "12"
    }
})
