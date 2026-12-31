/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
// The Calc mode walks of plans/archive/IronCalc-DB.md, in the browser on the qvt shell (./moq accept tools --spec
// CalcGrid): an entity's rows in the grid, then as the data sheet of a workbook drawn from the server's cells; the
// document saved, listed, exported as XLSX and deleted; and Records again as it was. The editing of
// plans/archive/IronCalc-DB2.md CG2: the fill handle, pointing, merges, borders and conditional formats. And a share
// taken away while the other person has the document open and a range of it on a dashboard (CalcShareFixtures).
spec({ timeout: 120 })

function gridPage() {
    const page = browser.newPage({ user: "john.doe" })
    page.allowProblems(/response: 404 Not Found .*\/apps\/userPhoto\?userId=EX_JOHN_DOE$/)
    return page
}

feature("an entity's rows open in Calc as a data sheet, and the document is saved, listed, exported and deleted", {
    expect() {
        const page = gridPage()
        page.goto("/qapps/tools/Data/Grid?entityName=moqui.basic.Enumeration&enumTypeId=ComparisonOperator").status == 200
        page.waitFor(() => !!(window.Tabulator && document.querySelector(".m-data-grid.tabulator") && document.querySelectorAll(".m-data-grid .tabulator-row").length >= 3))
        const recordRows = page.evaluate(() => {
            // the page's buttons by their label (a Quasar button's icon is a ligature in its text: its text without the icon)
            const label = (b) => Array.from(b.querySelectorAll(".block")).map((part) => part.textContent).join("").trim()
            window.walkButton = (text) => Array.from(document.querySelector(".m-data-grid").closest(".q-pa-sm").querySelectorAll("button")).find((b) => label(b).startsWith(text))
            window.walkTexts = () => Array.from(document.querySelectorAll(".m-calc-grid .tabulator-row")).map((row) => Array.from(row.querySelectorAll(".tabulator-cell")).map((cell) => cell.textContent))
            const count = Tabulator.findTable(".m-data-grid")[0].getRows().length
            window.walkButton("Calc").click()
            return count
        })
        recordRows >= 3
        // the sheet: a row header and lettered columns, the entity's fields in row 1, a record in row 2
        page.waitFor(() => { const rows = window.walkTexts(); return rows.length > 2 && rows[0].includes("enumId") && rows[1].some((text) => text.startsWith("ENTCO_")) })
        const sheet = JSON.parse(page.evaluate(() => JSON.stringify({ rows: window.walkTexts().slice(0, 2),
            headers: Array.from(document.querySelectorAll(".m-calc-grid .tabulator-col-title")).slice(0, 3).map((title) => title.textContent),
            tabs: Array.from(document.querySelectorAll(".m-calc-sheet .q-tab")).map((tab) => tab.textContent.replace("table_rows", "").trim()),
            bold: getComputedStyle(Array.from(document.querySelectorAll(".m-calc-grid .tabulator-row")[0].querySelectorAll(".tabulator-cell")).find((cell) => cell.textContent === "enumId")).fontWeight,
            recordsShown: document.querySelector(".m-data-grid:not(.m-calc-grid)").offsetParent !== null })))
        sheet.rows[0][0] == "1"
        sheet.rows[1][0] == "2"
        sheet.rows[0].includes("description")
        sheet.headers.map((title) => title.trim()).join(",") == ",A,B"
        sheet.tabs.join(",") == "Enumeration,Sheet1"
        Number(sheet.bold) >= 600
        sheet.recordsShown === false

        // save the document, find it in Documents, export it
        page.evaluate(() => { window.walkButton("Save document").click(); return true })
        page.waitFor(() => Array.from(document.querySelectorAll(".q-dialog .text-h6")).some((title) => title.textContent.includes("Save the document")))
        page.evaluate(() => {
            const input = document.querySelector(".q-dialog input")
            input.value = "Walk comparison operators"; input.dispatchEvent(new Event("input", { bubbles: true }))
            Array.from(document.querySelectorAll(".q-dialog button")).find((b) => b.textContent.includes("Save")).click()
            return true
        })
        page.waitFor(() => !document.querySelector(".q-dialog") && document.querySelector(".m-calc-sheet") && window.walkButton("Documents"))
        const listed = JSON.parse(page.evaluate(() => fetch(location.pathname.replace("/qapps/", "/apps/") + "/calcDocuments", { credentials: "same-origin" }).then((response) => response.text())))
        const doc = listed.documents.find((found) => found.title == "Walk comparison operators") || {}
        !!doc.definitionId
        page.evaluate(() => {
            window.downloads = []
            HTMLAnchorElement.prototype.click = function () { window.downloads.push(this.href) }
            window.walkButton("XLSX").click()
            return true
        })
        page.waitFor(() => window.downloads.length === 1)
        const download = JSON.parse(page.evaluate(() => fetch(window.downloads[0], { credentials: "same-origin" }).then((response) => response.arrayBuffer().then((buffer) =>
            JSON.stringify({ status: response.status, type: response.headers.get("content-type"), size: buffer.byteLength, zip: new TextDecoder().decode(buffer.slice(0, 2)) })))))
        download.status == 200
        download.type.includes("spreadsheetml")
        download.zip == "PK"
        download.size > 2000

        // Records again: the grid as it was
        page.evaluate(() => { window.walkButton("Records").click(); return true })
        page.waitFor(() => document.querySelector(".m-data-grid:not(.m-calc-grid)").offsetParent !== null && !document.querySelector(".m-calc-sheet"))
        page.evaluate(() => Tabulator.findTable(".m-data-grid")[0].getRows().length) == recordRows

        // the walk's document is deleted
        const deleted = JSON.parse(page.evaluate((id) => moqui.request(location.pathname.replace("/qapps/", "/apps/") + "/calcDelete", { method: "POST", params: { definitionId: id } }).then((result) => JSON.stringify(result.json || {})), doc.definitionId))
        !deleted.errors
        page.close()
    },
})

// CalcGrid in the Dashboards app (Phase 2b): an author starts a document over an entity, saves it, finds it in the list
// when the page is opened again, and deletes it.
feature("in Dashboards an author starts a document over an entity, saves it, opens it from the list and deletes it", {
    expect() {
        const page = gridPage()
        page.goto("/qapps/dashboards/CalcGrid").status == 200
        page.waitFor(() => Array.from(document.querySelectorAll("button")).some((b) => b.textContent.includes("New")))
        page.evaluate(() => {
            const label = (b) => Array.from(b.querySelectorAll(".block")).map((part) => part.textContent).join("").trim()
            window.walkButton = (text) => Array.from(document.querySelectorAll("button")).find((b) => label(b).startsWith(text))
            window.walkTexts = () => Array.from(document.querySelectorAll(".m-calc-grid .tabulator-row")).map((row) => Array.from(row.querySelectorAll(".tabulator-cell")).map((cell) => cell.textContent))
            window.walkBase = location.pathname.replace("/qapps/", "/apps/")
            return true
        })
        // the entities offered answer a term, and a document over one opens as a sheet
        const offered = page.evaluate(() => fetch(window.walkBase + "/calcEntities?term=basic.Enumeration", { credentials: "same-origin" }).then((response) => response.json()))
        offered.entityNames.includes("moqui.basic.Enumeration")
        page.evaluate(() => { window.walkButton("New").click(); return true })
        page.waitFor(() => !!document.querySelector(".q-dialog input"))
        page.evaluate(() => {
            const input = document.querySelector(".q-dialog .q-select input")
            input.focus(); input.value = "basic.Enumeration"; input.dispatchEvent(new Event("input", { bubbles: true }))
            return true
        })
        page.waitFor(() => Array.from(document.querySelectorAll(".q-menu .q-item")).some((item) => item.textContent.trim() == "moqui.basic.Enumeration"))
        page.evaluate(() => { Array.from(document.querySelectorAll(".q-menu .q-item")).find((item) => item.textContent.trim() == "moqui.basic.Enumeration").click(); return true })
        page.evaluate(() => {
            const title = Array.from(document.querySelectorAll(".q-dialog input")).find((input) => !input.closest(".q-select"))
            title.value = "Walk enumerations"; title.dispatchEvent(new Event("input", { bubbles: true }))
            return true
        })
        page.waitFor(() => { const b = Array.from(document.querySelectorAll(".q-dialog button")).find((b) => b.textContent.includes("Open")); return !!b && !b.disabled })
        page.evaluate(() => { Array.from(document.querySelectorAll(".q-dialog button")).find((b) => b.textContent.includes("Open")).click(); return true })
        page.waitFor(() => { const rows = window.walkTexts(); return rows.length > 2 && rows[0].includes("enumId") })
        // save, then the page again: the document is in the list and opens from it
        page.evaluate(() => { window.walkButton("Save document").click(); return true })
        page.waitFor(() => Array.from(document.querySelectorAll(".q-dialog .text-h6")).some((title) => title.textContent.includes("Save the document")))
        page.evaluate(() => { Array.from(document.querySelectorAll(".q-dialog button")).find((b) => b.textContent.includes("Save")).click(); return true })
        page.waitFor(() => !document.querySelector(".q-dialog") && !!window.walkButton("Delete"))
        const saved = page.evaluate(() => fetch(window.walkBase + "/calcDocuments", { credentials: "same-origin" }).then((response) => response.json()))
        const definitionId = (saved.documents.find((doc) => doc.title == "Walk enumerations") || {}).definitionId
        !!definitionId
        page.goto("/qapps/dashboards/CalcGrid?definitionId=" + encodeURIComponent(definitionId)).status == 200
        page.waitFor(() => { const rows = Array.from(document.querySelectorAll(".m-calc-grid .tabulator-row")); return rows.length > 2 && rows[0].textContent.includes("enumId") })
        const listed = page.evaluate(() => fetch(location.pathname.replace("/qapps/", "/apps/") + "/calcDocuments", { credentials: "same-origin" }).then((response) => response.json()))
        listed.documents.filter((doc) => doc.definitionId == definitionId && doc.title == "Walk enumerations").length == 1
        const deleted = page.evaluate((id) => moqui.request(location.pathname.replace("/qapps/", "/apps/") + "/calcDelete", { method: "POST", params: { definitionId: id } }).then((result) => result.json || {}), definitionId)
        !deleted.errors
        page.close()
    },
})

// Editing (Phase 3): in the Tools grid's Calc mode a sheet is added, a formula over the data sheet is typed in the formula
// bar and shows its value, a cell is made bold from the toolbar, and Undo takes the last edit back.
feature("in Calc a sheet is added, a formula over the data is typed in the bar, a cell is made bold, and Undo takes it back", {
    expect() {
        const page = gridPage()
        page.goto("/qapps/tools/Data/Grid?entityName=moqui.basic.Enumeration&enumTypeId=ComparisonOperator").status == 200
        page.waitFor(() => !!(window.Tabulator && document.querySelector(".m-data-grid.tabulator") && document.querySelectorAll(".m-data-grid .tabulator-row").length >= 3))
        page.evaluate(() => {
            const label = (b) => Array.from(b.querySelectorAll(".block")).map((part) => part.textContent).join("").trim()
            window.walkButton = (text) => Array.from(document.querySelector(".m-data-grid").closest(".q-pa-sm").querySelectorAll("button")).find((b) => label(b).startsWith(text))
            window.walkTexts = () => Array.from(document.querySelectorAll(".m-calc-grid .tabulator-row")).map((row) => Array.from(row.querySelectorAll(".tabulator-cell")).map((cell) => cell.textContent))
            window.walkTabs = () => Array.from(document.querySelectorAll(".m-calc-sheet .q-tab")).map((tab) => tab.textContent.replace("table_rows", "").trim())
            window.walkButton("Calc").click()
            return true
        })
        page.waitFor(() => { const rows = window.walkTexts(); return rows.length > 2 && rows[0].includes("enumId") })
        const dataRows = page.evaluate(() => { window.walkCount = String(window.walkTexts().filter((row) => row.some((text) => text.startsWith("ENTCO_"))).length); return Number(window.walkCount) })
        dataRows >= 3
        // one more sheet beside the data sheet
        page.evaluate(() => { document.querySelector('.m-calc-sheet button[aria-label="Add a sheet"]').click(); return true })
        page.waitFor(() => window.walkTabs().length == 3 && window.walkTexts().length > 2 && window.walkTexts()[0].every((text, index) => index == 0 || text == ""))
        // the formula bar: a name is completed, and the formula's value shows in the cell
        page.evaluate(() => {
            const bar = document.querySelector(".m-calc-formula")
            bar.focus(); bar.value = "=COUNTA(Enum"; bar.setSelectionRange(12, 12); bar.dispatchEvent(new Event("input", { bubbles: true }))
            return true
        })
        page.waitFor(() => Array.from(document.querySelectorAll(".m-calc-suggest-item")).some((item) => item.textContent == "Enumeration["))
        page.evaluate(() => {
            const bar = document.querySelector(".m-calc-formula")
            bar.value = "=COUNTA(Enumeration[enumId])"; bar.dispatchEvent(new Event("input", { bubbles: true }))
            bar.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }))
            return true
        })
        page.waitFor(() => window.walkTexts()[0][1] == window.walkCount)
        page.waitFor(() => document.querySelector(".m-calc-formula").value == "=COUNTA(Enumeration[enumId])")
        // bold from the toolbar, then Undo
        page.evaluate(() => { document.querySelector('.m-calc-toolbar button[aria-label="Bold"]').click(); return true })
        page.waitFor(() => Number(getComputedStyle(document.querySelectorAll(".m-calc-grid .tabulator-row")[0].querySelectorAll(".tabulator-cell")[1]).fontWeight) >= 600)
        page.evaluate(() => { document.querySelector('.m-calc-toolbar button[aria-label="Undo"]').click(); return true })
        page.waitFor(() => Number(getComputedStyle(document.querySelectorAll(".m-calc-grid .tabulator-row")[0].querySelectorAll(".tabulator-cell")[1]).fontWeight) < 600)
        page.evaluate(() => window.walkTexts()[0][1] == window.walkCount) === true
        page.close()
    },
})

// Editing in the browser (plans/archive/IronCalc-DB2.md CG2): on a sheet beside the data, the fill handle dragged down
// fills a series, a reference is pointed into the formula bar from the data sheet's tab (as its table's column), a
// range is merged and drawn as one box, a border and a conditional format are set, and Undo takes the format back.
feature("in Calc the fill handle fills down, a reference is pointed in from the data sheet, and cells are merged, bordered and formatted", {
    expect() {
        const page = gridPage()
        page.goto("/qapps/tools/Data/Grid?entityName=moqui.basic.Enumeration&enumTypeId=ComparisonOperator").status == 200
        page.waitFor(() => !!(window.Tabulator && document.querySelector(".m-data-grid.tabulator") && document.querySelectorAll(".m-data-grid .tabulator-row").length >= 3))
        page.evaluate(() => {
            const label = (b) => Array.from(b.querySelectorAll(".block")).map((part) => part.textContent).join("").trim()
            window.walkButton = (text) => Array.from(document.querySelector(".m-data-grid").closest(".q-pa-sm").querySelectorAll("button")).find((b) => label(b).startsWith(text))
            window.walkTexts = () => Array.from(document.querySelectorAll(".m-calc-grid .tabulator-row")).map((row) => Array.from(row.querySelectorAll(".tabulator-cell")).map((cell) => cell.textContent))
            window.walkTabs = () => Array.from(document.querySelectorAll(".m-calc-sheet .q-tab"))
            // a sheet cell by its row and column (A is 1), and a mouse event on it as Tabulator takes one
            window.walkCell = (row, column) => document.querySelectorAll(".m-calc-grid .tabulator-row")[row - 1].querySelectorAll(".tabulator-cell")[column]
            window.walkMouse = (element, type) => element.dispatchEvent(new MouseEvent(type, { bubbles: true, cancelable: true, button: 0, buttons: type === "mouseup" ? 0 : 1 }))
            window.walkSelect = (from, to) => {
                window.walkMouse(window.walkCell(from[0], from[1]), "mousedown")
                window.walkMouse(window.walkCell(to[0], to[1]), "mousemove")
                window.walkMouse(document, "mouseup")
                return true
            }
            window.walkType = (text) => {
                const bar = document.querySelector(".m-calc-formula")
                bar.focus(); bar.value = text; bar.setSelectionRange(text.length, text.length); bar.dispatchEvent(new Event("input", { bubbles: true }))
                bar.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }))
                return true
            }
            window.walkButton("Calc").click()
            return true
        })
        page.waitFor(() => { const rows = window.walkTexts(); return rows.length > 2 && rows[0].includes("enumId") })
        const dataRows = page.evaluate(() => { window.walkCount = String(window.walkTexts().filter((row) => row.some((text) => text.startsWith("ENTCO_"))).length); return Number(window.walkCount) })
        dataRows >= 3
        page.evaluate(() => { document.querySelectorAll(".m-calc-sheet .q-tab")[1].click(); return true })
        page.waitFor(() => window.walkTabs().length == 2 && window.walkTexts().length > 2 && window.walkTexts()[0].every((text, index) => index == 0 || text == ""))

        // 1 and 2 in A1 and A2, then the fill handle dragged from A1:A2 down to A5 fills the series
        page.evaluate(() => window.walkType("1"))
        page.waitFor(() => window.walkTexts()[0][1] == "1")
        page.evaluate(() => { window.walkSelect([2, 1], [2, 1]); return true })
        page.waitFor(() => document.querySelector(".m-calc-name").textContent.trim() == "A2")
        page.evaluate(() => window.walkType("2"))
        page.waitFor(() => window.walkTexts()[1][1] == "2")
        page.evaluate(() => window.walkSelect([1, 1], [2, 1]))
        page.waitFor(() => document.querySelector(".m-calc-name").textContent.trim() == "A1:A2" && !!document.querySelector(".m-calc-grid .tabulator-range-fill-handle"))
        page.evaluate(() => {
            window.walkMouse(document.querySelector(".m-calc-grid .tabulator-range-fill-handle"), "mousedown")
            window.walkMouse(window.walkCell(5, 1), "mousemove")
            window.walkMouse(document, "mouseup")
            return true
        })
        page.waitFor(() => [3, 4, 5].every((row) => window.walkTexts()[row - 1][1] == String(row)))

        // pointing: in B1 =COUNTA( is typed, the data sheet's tab chosen and its first column clicked: the bar takes the
        // table's column, and Enter writes it into B1 on its own sheet
        page.evaluate(() => { window.walkSelect([1, 2], [1, 2]); return true })
        page.waitFor(() => document.querySelector(".m-calc-name").textContent.trim() == "B1")
        page.evaluate(() => {
            const bar = document.querySelector(".m-calc-formula")
            bar.focus(); bar.value = "=COUNTA("; bar.setSelectionRange(8, 8); bar.dispatchEvent(new Event("input", { bubbles: true }))
            return true
        })
        // a press as the mouse makes one: mousedown (which the sheet takes in the capture phase), then the click
        page.evaluate(() => {
            const tab = window.walkTabs()[0]
            for (const type of ["mousedown", "mouseup", "click"]) window.walkMouse(tab, type)
            return true
        })
        page.waitFor(() => { const rows = window.walkTexts(); return rows.length > 2 && rows[0].includes("enumId") })
        page.evaluate(() => {
            const cell = window.walkCell(3, 1)
            for (const type of ["mousedown", "mouseup", "click"]) window.walkMouse(type === "mouseup" ? document : cell, type)
            return true
        })
        page.waitFor(() => document.querySelector(".m-calc-formula").value == "=COUNTA(Enumeration[enumId]")
        page.evaluate(() => {
            const bar = document.querySelector(".m-calc-formula")
            bar.focus(); bar.value += ")"; bar.setSelectionRange(bar.value.length, bar.value.length); bar.dispatchEvent(new Event("input", { bubbles: true }))
            bar.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }))
            return true
        })
        page.waitFor(() => window.walkTabs()[1].classList.contains("q-tab--active") && window.walkTexts().length > 2 && window.walkTexts()[0][2] == window.walkCount)

        // B3:C4 merged, its text in B3: one box over four cells, each drawing its slice
        page.evaluate(() => { window.walkSelect([3, 2], [3, 2]); return true })
        page.waitFor(() => document.querySelector(".m-calc-name").textContent.trim() == "B3")
        page.evaluate(() => window.walkType("one box"))
        page.waitFor(() => window.walkTexts()[2][2] == "one box")
        page.evaluate(() => window.walkSelect([3, 2], [4, 3]))
        page.waitFor(() => document.querySelector(".m-calc-name").textContent.trim() == "B3:C4")
        page.evaluate(() => { window.walkButton("Rows and columns").click(); return true })
        page.waitFor(() => Array.from(document.querySelectorAll(".q-menu .q-item")).some((item) => item.textContent.includes("Merge the cells selected")))
        page.evaluate(() => { Array.from(document.querySelectorAll(".q-menu .q-item")).find((item) => item.textContent.includes("Merge the cells selected")).click(); return true })
        // the table is built again with the box, and then reads its cells
        page.waitFor(() => Array.from(document.querySelectorAll(".m-calc-grid .tabulator-cell.m-calc-merged"), (cell) => cell.textContent).join() == "one box,one box,one box,one box")
        const merged = page.evaluate(() => {
            const slices = Array.from(document.querySelectorAll(".m-calc-grid .tabulator-cell.m-calc-merged .m-calc-box"))
            return { texts: slices.map((box) => box.textContent), lefts: slices.map((box) => box.style.left), width: slices[0].style.width }
        })
        merged.texts.every((text) => text == "one box")
        merged.lefts.includes("0px") && merged.lefts.some((left) => left != "0px")
        parseInt(merged.width, 10) > 150
        // a click on a covered cell selects the box
        page.evaluate(() => { window.walkSelect([4, 3], [4, 3]); return true })
        page.waitFor(() => document.querySelector(".m-calc-name").textContent.trim() == "B3:C4")

        // all borders on A1, then a rule that colours A1:A5 over 3, which Undo takes back
        page.evaluate(() => { window.walkSelect([1, 1], [1, 1]); return true })
        page.waitFor(() => document.querySelector(".m-calc-name").textContent.trim() == "A1")
        page.evaluate(() => { document.querySelector('.m-calc-toolbar button[aria-label="Borders"]').click(); return true })
        page.waitFor(() => !!document.querySelector('.q-menu button[aria-label="All borders"]'))
        page.evaluate(() => { document.querySelector('.q-menu button[aria-label="All borders"]').click(); return true })
        page.waitFor(() => (window.walkCell(1, 1).style.borderTop || "").includes("solid") && (window.walkCell(1, 1).style.borderRight || "").includes("solid"))
        page.evaluate(() => window.walkSelect([1, 1], [5, 1]))
        page.waitFor(() => document.querySelector(".m-calc-name").textContent.trim() == "A1:A5")
        page.evaluate(() => { document.querySelector('.m-calc-toolbar button[aria-label="Conditional formats"]').click(); return true })
        page.waitFor(() => !!document.querySelector(".m-calc-rules") && document.querySelector(".m-calc-rules").textContent.includes("No conditional formats"))
        page.evaluate(() => {
            const number = Array.from(document.querySelectorAll(".m-calc-rules .q-field")).find((field) => field.textContent.includes("Number")).querySelector("input")
            number.value = "3"; number.dispatchEvent(new Event("input", { bubbles: true }))
            return true
        })
        page.waitFor(() => { const add = Array.from(document.querySelectorAll(".m-calc-rules button")).find((b) => b.textContent.includes("Add")); return !!add && !add.disabled })
        page.evaluate(() => { Array.from(document.querySelectorAll(".m-calc-rules button")).find((b) => b.textContent.includes("Add")).click(); return true })
        page.waitFor(() => document.querySelector(".m-calc-rules").textContent.includes("Value > 3") && document.querySelector(".m-calc-rules").textContent.includes("A1:A5"))
        page.evaluate(() => { Array.from(document.querySelectorAll(".m-calc-rules button")).find((b) => b.textContent.includes("Close")).click(); return true })
        page.waitFor(() => !document.querySelector(".m-calc-rules") && window.walkCell(4, 1).style.backgroundColor == "rgb(255, 205, 210)"
            && window.walkCell(5, 1).style.backgroundColor == "rgb(255, 205, 210)" && !window.walkCell(3, 1).style.backgroundColor)
        page.evaluate(() => { document.querySelector('.m-calc-toolbar button[aria-label="Undo"]').click(); return true })
        page.waitFor(() => !window.walkCell(4, 1).style.backgroundColor && document.querySelectorAll(".m-calc-grid .tabulator-cell.m-calc-merged").length == 4)
        page.close()
    },
})

// Editing together: a document open in the Tools grid and in Dashboards › CalcGrid is one room. Each page sees the
// other's name and place, an edit in one shows in the other, and Discard takes everyone's unsaved edits back.
feature("two pages on one document see each other, an edit in one shows in the other, and Discard takes it back in both", {
    expect() {
        const first = gridPage()
        first.goto("/qapps/tools/Data/Grid?entityName=moqui.basic.Enumeration&enumTypeId=ComparisonOperator").status == 200
        first.waitFor(() => !!(window.Tabulator && document.querySelector(".m-data-grid.tabulator") && document.querySelectorAll(".m-data-grid .tabulator-row").length >= 3))
        const helpers = () => {
            const label = (b) => Array.from(b.querySelectorAll(".block")).map((part) => part.textContent).join("").trim()
            window.walkButton = (text) => Array.from(document.querySelectorAll("button")).find((b) => label(b).startsWith(text))
            window.walkTexts = () => Array.from(document.querySelectorAll(".m-calc-grid .tabulator-row")).map((row) => Array.from(row.querySelectorAll(".tabulator-cell")).map((cell) => cell.textContent))
            window.walkTabs = () => Array.from(document.querySelectorAll(".m-calc-sheet .q-tab"))
            window.walkChips = () => Array.from(document.querySelectorAll(".m-calc-sheet .q-chip")).map((chip) => chip.textContent.trim())
            return true
        }
        first.evaluate(helpers)
        first.evaluate(() => { window.walkButton("Calc").click(); return true })
        first.waitFor(() => { const rows = window.walkTexts(); return rows.length > 2 && rows[0].includes("enumId") })
        // the author's own sheet, which a new document has, then the document saved: its room is the document's now
        first.evaluate(() => { document.querySelectorAll(".m-calc-sheet .q-tab")[1].click(); return true })
        first.waitFor(() => window.walkTabs().length == 2 && window.walkTexts().length > 2)
        first.evaluate(() => { window.walkButton("Save document").click(); return true })
        first.waitFor(() => Array.from(document.querySelectorAll(".q-dialog .text-h6")).some((title) => title.textContent.includes("Save the document")))
        first.evaluate(() => {
            const input = document.querySelector(".q-dialog input")
            input.value = "Walk together"; input.dispatchEvent(new Event("input", { bubbles: true }))
            Array.from(document.querySelectorAll(".q-dialog button")).find((b) => b.textContent.includes("Save")).click()
            return true
        })
        first.waitFor(() => !document.querySelector(".q-dialog") && !!document.querySelector(".m-calc-sheet"))
        const listed = first.evaluate(() => fetch(location.pathname.replace("/qapps/", "/apps/") + "/calcDocuments", { credentials: "same-origin" }).then((response) => response.json()))
        const definitionId = (listed.documents.find((doc) => doc.title == "Walk together") || {}).definitionId
        !!definitionId
        // the second page opens it in Dashboards, on the author's sheet, and each sees the other
        const second = gridPage()
        second.goto("/qapps/dashboards/CalcGrid?definitionId=" + encodeURIComponent(definitionId)).status == 200
        second.waitFor(() => !!document.querySelector(".m-calc-sheet .q-tab"))
        second.evaluate(helpers)
        second.evaluate(() => { window.walkTabs()[1].click(); return true })
        second.waitFor(() => window.walkChips().length == 1)
        first.waitFor(() => window.walkChips().length == 1)
        // the first page's place on the author's sheet shows as an outline in the second
        first.evaluate(() => { window.walkTabs()[1].click(); return true })
        first.waitFor(() => window.walkTexts().length > 2 && window.walkTexts()[0].every((text, index) => index == 0 || text == ""))
        first.evaluate(() => {
            const cell = document.querySelectorAll(".m-calc-grid .tabulator-row")[1].querySelectorAll(".tabulator-cell")[2]
            for (const type of ["mousedown", "mouseup", "click"]) cell.dispatchEvent(new MouseEvent(type, { bubbles: true, button: 0 }))
            return true
        })
        second.waitFor(() => (document.querySelectorAll(".m-calc-grid .tabulator-row")[1].querySelectorAll(".tabulator-cell")[2].style.boxShadow || "").includes("inset"))
        // an edit in the first shows in the second, with the unsaved count
        first.evaluate(() => {
            const bar = document.querySelector(".m-calc-formula")
            bar.focus(); bar.value = "together"; bar.dispatchEvent(new Event("input", { bubbles: true }))
            bar.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }))
            return true
        })
        first.waitFor(() => window.walkTexts().some((row) => row.includes("together")))
        second.waitFor(() => window.walkTexts().some((row) => row.includes("together")) && document.querySelector(".m-calc-sheet").textContent.includes("1 unsaved edit"))
        // Discard in the second takes it back in both
        second.evaluate(() => { window.walkButton("Discard").click(); return true })
        second.waitFor(() => Array.from(document.querySelectorAll(".q-dialog button")).some((b) => b.textContent.includes("OK")))
        second.evaluate(() => { Array.from(document.querySelectorAll(".q-dialog button")).find((b) => b.textContent.includes("OK")).click(); return true })
        second.waitFor(() => !window.walkTexts().some((row) => row.includes("together")))
        first.waitFor(() => !!document.querySelector(".m-calc-sheet") && window.walkTexts().length > 2 && !window.walkTexts().some((row) => row.includes("together")))
        const deleted = first.evaluate((id) => moqui.request(location.pathname.replace("/qapps/", "/apps/") + "/calcDelete", { method: "POST", params: { definitionId: id } }).then((result) => result.json || {}), definitionId)
        !deleted.errors
        second.close()
        first.close()
    },
})

// A share taken away (DASH-UI-008): john.doe's document is shared with CALC_SHARE_WALK, and calc.share.walk has it open in
// Dashboards › CalcGrid and a range of it on a dashboard of theirs. When john.doe saves it shared with no group, the open
// editor stops: its next edit or read is sent to open the document again, which is refused, and the page says the
// document is no longer available instead of showing its cells. The open dashboard's range panel follows the document
// with no reload: it shows john.doe's edit, and when the share is taken away its values go and it says the range is not
// available. john.doe's cell is as john.doe left it.
feature("a share taken away stops the other person's open editor and range panel, and the owner's cell stays", {
    expect() {
        const owner = gridPage()
        owner.goto("/qapps/tools/Data/Grid?entityName=moqui.basic.Enumeration&enumTypeId=ComparisonOperator").status == 200
        const grid = "/apps/tools/Data/Grid/"
        const definitionId = "walk-calc-share"
        const setup = owner.evaluate(async ([grid, definitionId]) => {
            const post = (name, params) => moqui.request(grid + name, { method: "POST", params }).then((result) => result.json || {})
            await post("calcDelete", { definitionId })
            const opened = await post("calcOpen", { sourceJson: JSON.stringify({ type: "entity", entityName: "moqui.basic.Enumeration", conditions: { enumTypeId: "ComparisonOperator" } }),
                columnsJson: JSON.stringify(["enumId"]) })
            await post("calcEdit", { roomId: opened.roomId, opsJson: JSON.stringify([{ op: "renameSheet", sheet: 1, name: "Notes" },
                { op: "input", sheet: 1, row: 1, column: 1, value: "Shared range" }, { op: "input", sheet: 1, row: 2, column: 1, value: "saved value" }]) })
            const saved = await post("calcSave", { roomId: opened.roomId, title: "Walk share", definitionId, userGroupId: "CALC_SHARE_WALK" })
            return { roomId: saved.roomId, errors: saved.errors || null }
        }, [grid, definitionId])
        !setup.errors
        !!setup.roomId

        // the other person: the document open on its Notes sheet, and a range of it on their dashboard
        const editor = browser.newPage({ user: "calc.share.walk", password: "CalcShareWalk1!!" })
        editor.allowProblems(/userPhoto\?userId=/)
        editor.goto("/qapps/dashboards/CalcGrid?definitionId=" + definitionId).status == 200
        editor.waitFor(() => document.querySelectorAll(".m-calc-sheet .q-tab").length == 2)
        editor.evaluate(() => {
            window.walkTexts = () => Array.from(document.querySelectorAll(".m-calc-grid .tabulator-row")).map((row) => Array.from(row.querySelectorAll(".tabulator-cell")).map((cell) => cell.textContent))
            document.querySelectorAll(".m-calc-sheet .q-tab")[1].click()
            return true
        })
        editor.waitFor(() => window.walkTexts().some((row) => row.includes("saved value")))
        const added = editor.evaluate((definitionId) => moqui.request("/apps/dashboards/CalcGrid/calcAddPanel", { method: "POST",
            params: { definitionId, dashboardId: "walk-calc-share-board", range: "Notes!A1:A2", panelTitle: "Walk range", visualization: "table" } }).then((result) => result.json || {}), definitionId)
        !added.errors
        const board = browser.newPage({ user: "calc.share.walk", password: "CalcShareWalk1!!" })
        board.allowProblems(/userPhoto\?userId=/)
        board.goto("/qapps/dashboards/Dashboard?definitionId=walk-calc-share-board").status == 200
        board.waitFor(() => !!document.querySelector(".m-report-panel") && document.querySelector(".m-report-dashboard").textContent.includes("saved value"))
        // the open dashboard follows the document: the owner's edit shows in its panel, with no reload
        board.evaluate(() => { window.walkMounted = document.querySelector(".m-report-dashboard"); return true })
        const edited = owner.evaluate(([grid, roomId]) => moqui.request(grid + "calcEdit", { method: "POST",
            params: { roomId, opsJson: JSON.stringify([{ op: "input", sheet: 1, row: 2, column: 1, value: "live value" }]) } }).then((result) => (result.json || {}).errors || null), [grid, setup.roomId])
        edited == null
        board.waitFor(() => window.walkMounted === document.querySelector(".m-report-dashboard") && window.walkMounted.textContent.includes("live value"))

        // the owner takes the share away
        const unshared = owner.evaluate(([grid, roomId]) => moqui.request(grid + "calcSave", { method: "POST", params: { roomId, title: "Walk share", userGroupId: "" } })
            .then((result) => (result.json || {}).errors || null), [grid, setup.roomId])
        unshared == null
        // the open editor's next edit (or the read the change set off) is refused: its cells are gone, and it says why
        editor.evaluate(() => {
            const rows = document.querySelectorAll(".m-calc-grid .tabulator-row")
            const bar = document.querySelector(".m-calc-formula")
            if (!rows.length || !bar) return false
            const cell = rows[1].querySelectorAll(".tabulator-cell")[1]
            for (const type of ["mousedown", "mouseup", "click"]) cell.dispatchEvent(new MouseEvent(type, { bubbles: true, button: 0 }))
            bar.focus(); bar.value = "stale write"; bar.dispatchEvent(new Event("input", { bubbles: true }))
            bar.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }))
            return true
        })
        editor.waitFor(() => !!document.querySelector(".m-calc-unavailable") && !document.querySelector(".m-calc-grid"), { timeout: 20 })
        editor.text().includes("no longer available to you")
        // the open dashboard's range panel, with no reload, no longer shows the range and says it is not available
        board.waitFor(() => window.walkMounted === document.querySelector(".m-report-dashboard") && !window.walkMounted.textContent.includes("live value")
            && !window.walkMounted.textContent.includes("Shared range") && window.walkMounted.textContent.includes("may not read"))
        !/Error rendering|Exception in render|Internal Server Error/.test(board.text())
        // and opened again, it is the same
        board.goto("/qapps/dashboards/Dashboard?definitionId=walk-calc-share-board").status == 200
        board.waitFor(() => !!document.querySelector(".m-report-panel"))
        !board.text().includes("live value")

        // the owner's cell is as it was saved
        const mine = owner.evaluate(([grid, roomId]) => moqui.request(grid + "calcCells", { params: { roomId, sheet: 1, row: 1, column: 1, width: 1, height: 2 } })
            .then((result) => result.json || {}), [grid, setup.roomId])
        !mine.errors
        const cellTexts = JSON.stringify(Array.from(mine.texts || []).map((cell) => [cell.row, cell.column, cell.text]))
        cellTexts == JSON.stringify([[1, 1, "Shared range"], [2, 1, "live value"]])
        !JSON.stringify(mine).includes("stale write")
        // the panel taken off the board, the document is deleted
        const removed = board.evaluate((panelId) => moqui.request("/apps/dashboards/Dashboard/removePanel", { method: "POST",
            params: { definitionId: "walk-calc-share-board", panelId } }).then((result) => result.json || {}), added.panelId)
        removed.removed == added.panelId
        const deleted = owner.evaluate(([grid, definitionId]) => moqui.request(grid + "calcDelete", { method: "POST", params: { definitionId } })
            .then((result) => (result.json || {}).errors || null), [grid, definitionId])
        deleted == null
        board.close()
        editor.close()
        owner.close()
    },
})
