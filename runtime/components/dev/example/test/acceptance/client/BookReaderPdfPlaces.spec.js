// The places in a PDF in m-book-reader (/qapps/gallery/Book): by the number of a page and back, the same over each way of showing the file, taken again with the settings when it is opened again, and a
// page at which the browser stopped. What is checked at each change is in test/client/BookReaderPdf.spec.js.
// Run: moqui test-client example --serve --acceptance --spec BookReaderPdfPlaces
const user = params.user ?? "john.doe"
const password = params.password ?? "moqui"

let page

// the pages have the focus, so that keys go to them
const isIn = () => page.waitFor(() => { const at = document.querySelector(".m-book iframe").contentDocument; return !document.querySelector(".m-book-panel") && at.hasFocus() && at.activeElement.tagName === "IFRAME" })
// into the pages: a panel that closes gives the focus back to them
const enter = () => { press("[data-book-contents]"); page.waitFor(() => !!document.querySelector(".m-book-panel")); press("[data-book-contents]"); isIn() }
const isAt = (text) => page.waitFor((text) => ` ${document.querySelector(".m-book-foot-line")?.innerText.replace(/\s+/g, " ")}`.includes(` ${text}`), { arg: text })
const press = (selector) => page.waitFor((selector) => { const one = document.querySelector(selector); if (one) one.click(); return !!one }, { arg: selector })
const open = (name) => {
    // the menu of the time before is gone, as its lines would be found
    page.waitFor(() => !document.querySelector(".q-menu"))
    press(".m-book-bar .q-select")
    page.waitFor((name) => { const one = Array.from(document.querySelectorAll(".q-menu [role=option]")).find((el) => el.innerText === name); if (one) one.click(); return !!one }, { arg: name })
}
const line = (label) => page.waitFor((label) => { const one = Array.from(document.querySelectorAll(".m-book-line")).find((el) => el.innerText === label); if (one) one.click(); return !!one }, { arg: label })
// every page that was begun is on the screen: its note is gone
const isDrawn = () => page.waitFor(() => !Object.keys(localStorage).some((key) => key.includes("moqui.book.open.")))

spec({
    setupSpec() {
        login(user, password)
        page = browser.newPage({ user, password, viewport: { width: 1000, height: 700 }, timeout: 30 })
        page.allowProblems(/userPhoto\?userId=/)
        page.goto("/qapps/gallery/Book")
        isAt("0%")
        open("PDF")
        isAt("Page i (1 of 12)")
    },
})

feature("a page is gone to by its number, and there is a way back", {
    expect() {
        press("[data-book-contents]")
        line("The Lane")
        isAt("Page 1 (3 of 12)")
        page.fill(".m-book-ask input", "6")
        press(".m-book-ask button")
        isAt("Page 6 (8 of 12)")
        // a picture without words is said to be one
        isAt("No text on this page")
        press("[data-book-back]")
        isAt("Page 1 (3 of 12)")
    },
})

feature("a place that nobody moved stays in each way of showing the file", {
    expect() {
        press("[data-book-contents]")
        press("[data-book-settings]")
        page.waitFor(() => !!document.querySelector(".m-book-size [aria-live]"))
        const ways = [["flow:paged", "flow:scrolled"], ["fit:page", "fit:width"], ["columns:2", "columns:1"]]
        ways.forEach(([there, back]) => {
            [there, back, there, back].forEach((way) => {
                press(`[data-book-set='${way}']`)
                page.waitFor((way) => document.querySelector(`[data-book-set='${way}']`).getAttribute("aria-pressed") === "true", { arg: way })
                page.settle()
                isAt("Page 1 (3 of 12)")
            })
        })
        page.evaluate(() => { const box = document.querySelector(".m-book"); box.style.width = "600px"; return true })
        page.settle()
        isAt("Page 1 (3 of 12)")
        page.evaluate(() => { document.querySelector(".m-book").style.width = ""; return true })
        page.settle()
        isAt("Page 1 (3 of 12)")
        page.keyboard.press("Escape")
        press("[data-book-contents]")
    },
})

feature("the size and the place stay when the file is opened again", {
    expect() {
        press("[data-book-tab=contents]")
        line("The Long Way")
        isAt("Page 7 (9 of 12)")
        press("[data-book-contents]")
        press("[data-book-settings]")
        page.waitFor(() => !!document.querySelector(".m-book-size [aria-live]"))
        const size = page.evaluate(() => parseInt(document.querySelector(".m-book-size [aria-live]").innerText))
        press("[data-book-larger]")
        page.waitFor((size) => parseInt(document.querySelector(".m-book-size [aria-live]").innerText) > size, { arg: size })
        press("[data-book-set='flow:paged']")
        press("[data-book-set='fit:page']")
        page.keyboard.press("Escape")
        // the second of two pages beside each other, and still the place
        isAt("Page 7 (9 of 12) · 67%")
        open("Text")
        page.waitFor(() => document.querySelector(".m-book-title").innerText === "The Lane")
        open("PDF")
        isAt("Page 7 (9 of 12) · 67%")
        isDrawn()
    },
})

feature("a page at which the browser stopped is drawn again only when the person asks for it", {
    expect() {
        page.evaluate(() => {
            const own = Storage.prototype.setItem
            Storage.prototype.setItem = function (key, value) { if (key.includes("moqui.book.open.")) (window.notes = window.notes || []).push(value); return own.call(this, key, value) }
            return true
        })
        open("Text")
        page.waitFor(() => document.querySelector(".m-book-title").innerText === "The Lane")
        page.evaluate(() => { window.notes = []; return true })
        open("PDF")
        page.waitFor(() => window.notes?.some((note) => JSON.parse(note).member === 9))
        isDrawn()
        // as a browser leaves it that was closed over page 9
        page.evaluate(() => { localStorage.setItem(moqui.scopedKey(`moqui.book.open.${moqui.config.userId}/ended.1.1`), window.notes.find((note) => JSON.parse(note).member === 9)); return true })
        open("Text")
        page.waitFor(() => document.querySelector(".m-book-title").innerText === "The Lane")
        open("PDF")
        isAt("(")
        page.settle()
        page.evaluate(() => Object.keys(localStorage).some((key) => key.endsWith("/ended.1.1")))
        // its button is in the frame, the first thing after the pages; whether it is there yet cannot be seen from here, so it is
        // pressed again when nothing came of it
        const isAsked = () => page.evaluate(() => !Object.keys(localStorage).some((key) => key.endsWith("/ended.1.1")))
        for (let tries = 0; tries < 5 && !isAsked(); tries++) {
            enter()
            page.keyboard.press("Tab")
            page.keyboard.press("Enter")
            for (let waits = 0; waits < 15 && !isAsked(); waits++) sleep(200)
        }
        isDrawn()
    },
})
