/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
// The demo administrator types in both grids with nothing set up first (./moq test-client tools --spec GridTyping):
// Records opens a cell's editor on the key typed, and Calc's data sheet, whose rows are the database's, says so and leads
// to the sheet beside it that every new document has. Nothing is saved.
spec({ timeout: 60 })

feature("a key typed on a cell edits it, in Records and on Calc's own sheet", {
    expect() {
        const page = browser.newPage({ user: "john.doe" })
        page.allowProblems(/response: 404 Not Found .*\/apps\/Commons\/Settings\/Account\/userPhoto\?userId=EX_JOHN_DOE$/)
        page.goto("/qapps/tools/Data/Grid?entityName=moqui.basic.Enumeration&enumTypeId=ComparisonOperator").status == 200
        page.waitFor(() => !!(window.Tabulator && document.querySelectorAll(".m-data-grid .tabulator-row").length >= 3))
        // Records: a click selects the description, a key opens its editor with that key in it
        page.evaluate(() => {
            window.press = (element, key) => element.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }))
            window.pick = (cell) => { for (const type of ["mousedown", "mouseup", "click"]) cell.dispatchEvent(new MouseEvent(type, { bubbles: true, cancelable: true, button: 0 })) }
            window.button = (text) => Array.from(document.querySelectorAll("button")).find((b) => Array.from(b.querySelectorAll(".block")).map((part) => part.textContent).join("").trim().startsWith(text))
            const cell = document.querySelector(".m-data-grid .tabulator-row .tabulator-cell[tabulator-field=description]")
            window.pick(cell); window.press(cell, "Z")
            return true
        })
        page.waitFor(() => { const input = document.querySelector(".m-data-grid .tabulator-cell[tabulator-field=description] input, .m-data-grid .tabulator-cell[tabulator-field=description] textarea"); return !!input && input.value === "Z" })
        page.evaluate(() => { window.press(document.activeElement, "Escape"); return true })
        // a key of an existing row is not changed, and the page says why
        page.evaluate(() => { const cell = document.querySelector(".m-data-grid .tabulator-row .tabulator-cell[tabulator-field=enumId]"); window.pick(cell); window.press(cell, "Z"); return true })
        page.waitFor(() => Array.from(document.querySelectorAll(".q-notification")).some((one) => one.textContent.includes("Read only")))

        // Calc: the data sheet says what it is, and a key typed on it leads to the sheet to type in
        page.evaluate(() => { window.button("Calc").click(); return true })
        page.waitFor(() => document.querySelectorAll(".m-calc-grid .tabulator-row").length > 2 && !!document.querySelector(".m-calc-data-note"))
        page.evaluate(() => Array.from(document.querySelectorAll(".m-calc-sheet .q-tab__label")).map((tab) => tab.textContent.trim()).join(",")) == "Enumeration,Sheet1"
        page.evaluate(() => { window.press(document.querySelector(".m-calc-grid"), "7"); return true })
        page.waitFor(() => Array.from(document.querySelectorAll(".q-notification")).some((one) => one.textContent.includes("Type in Sheet1")))
        page.evaluate(() => { window.button("Type in Sheet1").click(); return true })
        page.waitFor(() => !document.querySelector(".m-calc-data-note") && document.querySelectorAll(".m-calc-grid .tabulator-row").length > 2)
        page.evaluate(() => { window.press(document.querySelector(".m-calc-grid"), "7"); return true })
        page.waitFor(() => { const input = document.querySelector(".m-calc-cell-editor"); return !!input && input.value === "7" })
        page.evaluate(() => { window.press(document.querySelector(".m-calc-cell-editor"), "Enter"); return true })
        page.waitFor(() => Array.from(document.querySelectorAll(".m-calc-grid .tabulator-row")[0].querySelectorAll(".tabulator-cell")).some((cell) => cell.textContent.trim() === "7"))
        page.close()
    },
})
