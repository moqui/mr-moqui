// m-book-reader over the made book of /qapps/gallery/Book, by its keys as a person reads: the text in its frame, the place given out and taken
// again at the opening, a note, a link out of the book, the search, and what is asked for while a chapter is laid out. What a page that the
// server had not cleaned may do is in webroot's WebrootBookPage.spec.js.
// Run: moqui test-client example --serve --spec BookReader
const user = params.user ?? "john.doe"
const password = params.password ?? "moqui"

let page

const count = () => page.evaluate(() => document.querySelector(".m-book-foot-line").innerText.replace(/\s+/g, " ").trim())
// (0% is not the end of 100%)
const isAt = (text) => page.waitFor((text) => ` ${document.querySelector(".m-book-foot-line")?.innerText.replace(/\s+/g, " ")}`.includes(` ${text}`), { arg: text })
// a click that waits for nothing: what it brings is waited for by name
const press = (selector) => page.evaluate((selector) => { document.querySelector(selector).click(); return true }, selector)

spec({
    setupSpec() {
        login(user, password)
        page = browser.newPage({ user, password, viewport: { width: 1000, height: 700 }, timeout: 30 })
        page.allowProblems(/userPhoto\?userId=/)
    },
})

feature("the frame of a book has a policy that lets in the reader's script alone and asks for nothing", {
    expect() {
        const answer = http.get("/bookFrame")
        const policy = answer.header("content-security-policy")
        answer.status == 200
        /script-src 'nonce-[\w-]{20,}';/.test(policy)
        ["default-src", "connect-src", "frame-src", "worker-src", "object-src", "form-action", "base-uri"].every((name) => policy.includes(`${name} 'none'`))
        http.get("/bookFrame").header("content-security-policy") != policy
    },
})

feature("by the keys: a page is turned, a note is shown beside the text, and a link out of the book is asked about", {
    expect() {
        page.goto("/qapps/gallery/Book")
        isAt("0%")
        // a page of the book is of no origin, and may run nothing but the reader's script
        page.evaluate(() => Array.from(document.querySelector(".m-book iframe").contentDocument.querySelectorAll("iframe"), (el) => el.getAttribute("sandbox")).every((text) => text === "allow-scripts"))
        page.settle()
        page.keyboard.press("ArrowRight")
        isAt("1 of ")
        page.settle()
        page.keyboard.press("Tab")
        page.keyboard.press("Enter")
        page.waitFor(() => document.querySelector(".m-book-footnote")?.innerText.includes("A note at the end of the chapter"))
        page.keyboard.press("Escape")
        page.waitFor(() => !document.querySelector(".m-book-footnote"))
        page.keyboard.press("Tab")
        page.keyboard.press("Tab")
        page.keyboard.press("Enter")
        page.waitFor(() => document.querySelector(".m-book-address")?.innerText === "https://example.com/lane?from=book")
        page.getByRole("button", { name: "Stay", exact: true }).click()
        page.waitFor(() => !document.querySelector(".m-book-address"))
    },
})

feature("the book opens again where it was left, and words are found", {
    expect() {
        press("[data-book-step='1']")
        isAt("2 of ")
        const place = count()
        for (const [name, title] of [["Pictures", "Four Seasons"], ["Text", "The Lane"]]) {
            press(".m-book-bar .q-select")
            page.waitFor((name) => { const one = Array.from(document.querySelectorAll(".q-menu [role=option]")).find((el) => el.innerText === name); if (one) one.click(); return !!one }, { arg: name })
            page.waitFor((title) => document.querySelector(".m-book-title").innerText === title, { arg: title })
        }
        isAt("2 of ")
        count() == place
        press("[data-book-search]")
        press("[data-book-bookmark]")
        page.waitFor(() => document.querySelector("[data-book-bookmark]").getAttribute("aria-pressed") === "true")
        page.fill("[data-book-query] input, input[data-book-query]", "twentieth")
        press(".m-book-ask button")
        page.waitFor(() => document.querySelectorAll("[data-book-find]").length === 1)
    },
})

feature("a note that is being written stays open as the window gets smaller, until it is left", {
    expect() {
        const written = () => page.evaluate(() => document.querySelector(".m-book-pop-note textarea")?.value ?? null)
        press("[data-book-search]")
        page.evaluate(() => { document.querySelector(".m-book iframe").focus(); return true })
        page.settle()
        page.keyboard.press("Tab")
        page.keyboard.press("Control+A")
        page.waitFor(() => { const one = document.querySelector("[data-book-note]"); if (one) one.click(); return !!one })
        page.waitFor(() => document.activeElement.matches(".m-book-pop-note textarea"))
        page.keyboard.type("By the water")
        // as low as with the keyboard of a phone, and narrower than the width at which the application changes its layout
        for (const [width, height] of [[560, 420], [1000, 700]]) {
            page.setViewport(width, height)
            page.waitFor((width) => window.innerWidth === width && document.querySelector(".m-book").getBoundingClientRect().width <= width, { arg: width })
            page.settle()
            written() == "By the water"
            // all of its box can be seen
            page.waitFor(() => { const box = document.querySelector(".m-book-pop").getBoundingClientRect(), stage = document.querySelector(".m-book-stage").getBoundingClientRect(); return box.top >= stage.top && box.bottom <= stage.bottom })
        }
        press("[data-book-note-cancel]")
        page.waitFor(() => !document.querySelector(".m-book-pop, .m-book.is-narrow"))
        press("[data-book-search]")
        page.waitFor(() => !!document.querySelector("[data-book-tab=contents]"))
    },
})

feature("a note goes from its field only when the server has it, and one that is saved again is the same mark", {
    expect() {
        const written = () => page.evaluate(() => document.querySelector(".m-book-pop-note textarea")?.value ?? null)
        press("[data-book-search]")
        page.evaluate(() => {
            const own = window.fetch
            window.isAway = true
            window.fetch = (url, more) => String(url).includes("/Book/keep") && window.isAway ? Promise.reject(new TypeError("no connection")) : own(url, more)
            document.querySelector(".m-book iframe").focus()
            return true
        })
        page.settle()
        page.keyboard.press("Tab")
        page.keyboard.press("Control+A")
        page.waitFor(() => { const one = document.querySelector("[data-book-note]"); if (one) one.click(); return !!one })
        page.waitFor(() => document.activeElement.matches(".m-book-pop-note textarea"))
        page.keyboard.type("Under the bridge")
        press(".m-book-pop-note [type=submit]")
        page.waitFor(() => document.querySelector("[data-book-note-problem]")?.innerText.includes("not saved"))
        written() == "Under the bridge"
        page.evaluate(() => { window.isAway = false; document.querySelector(".m-book-pop-note [type=submit]").click(); return true })
        page.waitFor(() => !document.querySelector(".m-book-pop"))
        press("[data-book-search]")
        page.waitFor(() => { const one = document.querySelector("[data-book-tab=notes]"); if (one) one.click(); return !!one })
        page.waitFor(() => Array.from(document.querySelectorAll(".m-book-note"), (el) => el.innerText).join() === "Under the bridge")
    },
})

feature("what is asked for while a chapter is laid out waits for it: a turn, and a new size of the text", {
    expect() {
        const lines = (label) => page.waitFor((label) => { const one = Array.from(document.querySelectorAll(".m-book-line")).find((el) => el.innerText === label); if (one) one.click(); return !!one }, { arg: label })
        const isIn = (chapter) => page.waitFor((chapter) => document.querySelector(".m-book-chapter").innerText === chapter, { arg: chapter })
        const screens = () => Number(/of (\d+)/.exec(count())[1])
        press("[data-book-tab=contents]")
        lines("The Gate")
        isIn("The Gate")
        const before = screens()
        lines("The Lane")
        isIn("The Lane")
        page.evaluate(() => {
            Array.from(document.querySelectorAll(".m-book-line")).find((el) => el.innerText === "The Gate").click()
            document.querySelector("[data-book-step='1']").click()
            for (let n = 0; n < 5; n++) document.querySelector(".m-book").dispatchEvent(new KeyboardEvent("keydown", { key: "+", bubbles: true, cancelable: true }))
            return true
        })
        isIn("The Gate")
        isAt("2 of ")
        screens() > before
    },
})

feature("the end of the book is its last page of text, also after a page of notes was read beside it", {
    expect() {
        const key = (key) => page.evaluate((key) => { document.querySelector(".m-book").dispatchEvent(new KeyboardEvent("keydown", Object.assign({ bubbles: true, cancelable: true }, key))); return true }, key)
        key({ key: "End", ctrlKey: true })
        isAt("100%")
        page.evaluate(() => {
            const own = window.fetch
            const text = '<html xmlns="http://www.w3.org/1999/xhtml"><head><title>x</title></head><body><p>One <a href="book:OEBPS/notes.xhtml">note</a></p></body></html>'
            window.fetch = (url, more) => decodeURIComponent(String(url)).includes("title.xhtml") ? Promise.resolve(new Response(text, { headers: { "Content-Type": "application/xhtml+xml" } })) : own(url, more)
            return true
        })
        // with the contents closed the page has the keys
        key({ key: "c" })
        key({ key: "Home", ctrlKey: true })
        isAt("0%")
        page.settle()
        page.keyboard.press("Tab")
        page.keyboard.press("Enter")
        // the notes stand after all of the text, and are not its end
        isAt("99%")
        key({ key: "End", ctrlKey: true })
        isAt("100%")
        press("[data-book-back]")
        isAt("99%")
        press("[data-book-step='-1']")
        isAt("100%")
    },
})

feature("a chapter that is too much to be shown is said to be, with a way on to the next one", {
    expect() {
        page.evaluate(() => {
            const own = window.fetch
            window.fetch = (url, more) => decodeURIComponent(String(url)).includes("two.xhtml") ? Promise.resolve(new Response("", { status: 422 })) : own(url, more)
            document.querySelector(".m-book").dispatchEvent(new KeyboardEvent("keydown", { key: "c", bubbles: true, cancelable: true }))
            return true
        })
        const isIn = (chapter) => page.waitFor((chapter) => document.querySelector(".m-book-chapter").innerText === chapter, { arg: chapter })
        page.waitFor(() => { const one = Array.from(document.querySelectorAll(".m-book-line")).find((el) => el.innerText === "The Water"); if (one) one.click(); return !!one })
        page.waitFor(() => document.querySelector(".m-book-state")?.innerText.includes("too complicated to be shown"))
        press(".m-book-state button")
        page.waitFor(() => !document.querySelector(".m-book-state"))
        isIn("The Long Way")
    },
})

feature("a chapter at which the browser stopped is laid out again only when the person asks for it", {
    expect() {
        const open = (name) => {
            press(".m-book-bar .q-select")
            page.waitFor((name) => { const one = Array.from(document.querySelectorAll(".q-menu [role=option]")).find((el) => el.innerText === name); if (one) one.click(); return !!one }, { arg: name })
        }
        const notes = () => page.evaluate(() => Object.keys(localStorage).filter((key) => key.includes("moqui.book.open.")).length)
        open("Pictures")
        page.waitFor(() => document.querySelector(".m-book-title").innerText === "Four Seasons")
        // nothing is left of a chapter that came; the note of one at which a page ended is as those that the reader writes
        page.waitFor(() => !Object.keys(localStorage).some((key) => key.includes("moqui.book.open.")))
        page.evaluate(async () => {
            const own = Storage.prototype.setItem
            Storage.prototype.setItem = function (key, value) { if (key.includes("moqui.book.open.")) window.lastNote = [key, value]; return own.call(this, key, value) }
            const book = await (await fetch("/apps/gallery/Book/book?kind=text")).json()
            const key = moqui.scopedKey(`moqui.book.open.${moqui.config.userId}/ended.1.1`)
            localStorage.setItem(key, JSON.stringify({ book: book.structureTag, member: book.spineList.findIndex((one) => one.path.includes("three.xhtml")), at: Date.now() }))
            return true
        })
        open("Text")
        page.waitFor(() => document.querySelector(".m-book-state")?.innerText.includes("The browser stopped at this chapter last time"))
        // it goes with a sign-out
        const kept = page.evaluate(() => { const all = Object.assign({}, localStorage); moqui.beforeLogoutHooks.forEach((hook) => { if (String(hook).includes("moqui.book.open.")) hook() }); return all })
        notes() == 0
        Object.keys(kept).some((key) => key.endsWith("/ended.1.1"))
        press("[data-book-anyway]")
        page.waitFor(() => !document.querySelector(".m-book-state") && document.querySelector(".m-book-chapter").innerText === "The Long Way")
        page.waitFor(() => !Object.keys(localStorage).some((key) => key.includes("moqui.book.open.")))
        Object.keys(JSON.parse(page.evaluate(() => window.lastNote[1]))).sort().join() == "at,book,member"
    },
})
