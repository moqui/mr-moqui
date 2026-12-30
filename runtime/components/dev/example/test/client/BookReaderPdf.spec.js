// m-book-reader over a PDF, the made one of /qapps/gallery/Book, by its keys as a person reads: the pages and what they are called, the contents, a link
// out of it, the search, a mark and a bookmark; then files that are locked and damaged. The rest is in test/acceptance/client/BookReaderPdfPlaces.spec.js, and
// what the frame of a PDF may ask for in crates/moqui-host/src/book_frame.rs.
// Run: moqui test-client example --serve --spec BookReaderPdf
const user = params.user ?? "john.doe"
const password = params.password ?? "moqui"
// a page with the words "Behind the lock", which opens with the password "lane" and does not let its text be copied
const LOCKED =
    "JVBERi0xLjQKMSAwIG9iajw8L1R5cGUvQ2F0YWxvZy9QYWdlcyAyIDAgUj4+ZW5kb2JqCjIgMCBvYmo8PC9UeXBlL1BhZ2VzL0tpZHNbMyAwIFJdL0NvdW50IDE+PmVuZG9iagozIDAgb2JqPDwvVH" +
    "lwZS9QYWdlL1BhcmVudCAyIDAgUi9NZWRpYUJveFswIDAgMzAwIDYwMF0vQ29udGVudHMgNCAwIFIvUmVzb3VyY2VzPDwvRm9udDw8L0YgNSAwIFI+Pj4+Pj5lbmRvYmoKNCAwIG9iajw8L0xlbmd0" +
    "aCA0NT4+c3RyZWFtCpw6aa+gnXtC7tBkMEFZLDcPgnul3UFQ5af0ZHSXFfzAQ2tJ4bTWHWCsuJ0X5AplbmRzdHJlYW1lbmRvYmoKNSAwIG9iajw8L1R5cGUvRm9udC9TdWJ0eXBlL1R5cGUxL0Jhc2" +
    "VGb250L1RpbWVzLVJvbWFuPj5lbmRvYmoKNiAwIG9iajw8L0ZpbHRlci9TdGFuZGFyZC9WIDEvUiAyL1AgLTYwL088OGRmYTAyNTMxOTY2MmE3NzQ0NDJmYjA3MmUzZDlmMTllOWQxMzBlYzA5YTRk" +
    "MDA2MWU3OGZlOTIwZjdhYjYyZj4vVTw4ZjhiNGRkMjM1ZDU2NzFlMjkwNjcwMDRhMDY0MmVjYmQ1YzVlMzM4ZDJkNzU5YWE5ZjRjMGM2NzA1ZWRmM2FiPj4+ZW5kb2JqCnhyZWYKMCA3CjAwMDAwMD" +
    "AwMDAgNjU1MzUgZiAKMDAwMDAwMDAwOSAwMDAwMCBuIAowMDAwMDAwMDUyIDAwMDAwIG4gCjAwMDAwMDAxMDEgMDAwMDAgbiAKMDAwMDAwMDIxMCAwMDAwMCBuIAowMDAwMDAwMzAwIDAwMDAwIG4g" +
    "CjAwMDAwMDAzNjMgMDAwMDAgbiAKdHJhaWxlcjw8L1NpemUgNy9Sb290IDEgMCBSL0VuY3J5cHQgNiAwIFIvSURbPDZkNmY3MTc1NjkyZDY3NjE2YzZjNjU3Mjc5MmQzMDMwPjw2ZDZmNzE3NTY5Mm" +
    "Q2NzYxNmM2YzY1NzI3OTJkMzAzMD5dPj4Kc3RhcnR4cmVmCjU0NwolJUVPRgo="

let page

// the pages have the focus, so that keys go to them
const isIn = () => page.waitFor(() => { const at = document.querySelector(".m-book iframe").contentDocument; return !document.querySelector(".m-book-panel") && at.hasFocus() && at.activeElement.tagName === "IFRAME" })
// into the pages: a panel that closes gives the focus back to them
const enter = (isOpen) => { if (!isOpen) press("[data-book-contents]"); page.waitFor(() => !!document.querySelector(".m-book-panel")); press("[data-book-contents]"); isIn() }
const isAt = (text) => page.waitFor((text) => ` ${document.querySelector(".m-book-foot-line")?.innerText.replace(/\s+/g, " ")}`.includes(` ${text}`), { arg: text })
const press = (selector) => page.waitFor((selector) => { const one = document.querySelector(selector); if (one) one.click(); return !!one }, { arg: selector })
const isSaid = (text) => page.waitFor((text) => document.querySelector(".m-book-state")?.innerText.includes(text), { arg: text })
const open = (name) => {
    press(".m-book-bar .q-select")
    page.waitFor((name) => { const one = Array.from(document.querySelectorAll(".q-menu [role=option]")).find((el) => el.innerText === name); if (one) one.click(); return !!one }, { arg: name })
}
const line = (label) => page.waitFor((label) => { const one = Array.from(document.querySelectorAll(".m-book-line")).find((el) => el.innerText === label); if (one) one.click(); return !!one }, { arg: label })
// every page that was begun is on the screen: its note is gone
const isDrawn = () => page.waitFor(() => !Object.keys(localStorage).some((key) => key.includes("moqui.book.open.")))
// the reader has another file in place of the made one, as text of base64
const give = (file) => page.evaluate((file) => {
    window.ownFetch = window.ownFetch || window.fetch
    const bytes = Uint8Array.from(atob(file), (one) => one.charCodeAt(0))
    window.fetch = (url, more) => {
        if (!String(url).includes("/gallery/Book/file")) return window.ownFetch(url, more)
        const [, from, to] = /bytes=(\d+)-(\d+)/.exec(more.headers.Range).map(Number), part = bytes.slice(from, to + 1)
        return Promise.resolve(new Response(part, { status: 206, headers: { "Content-Range": `bytes ${from}-${from + part.length - 1}/${bytes.length}` } }))
    }
    return true
}, file)

spec({
    setupSpec() {
        login(user, password)
        page = browser.newPage({ user, password, viewport: { width: 1000, height: 700 }, timeout: 30 })
        page.allowProblems(/userPhoto\?userId=/)
        page.goto("/qapps/gallery/Book")
        isAt("0%")
        open("PDF")
    },
})

feature("a PDF opens with its pages by what they are called, is drawn, and is turned by the keys", {
    expect() {
        isAt("Page i (1 of 12)")
        isDrawn()
        page.evaluate(() => document.querySelector(".m-book-title").innerText) == "The Lane, as a PDF"
        page.evaluate(() => Array.from(document.querySelector(".m-book iframe").contentDocument.querySelectorAll("iframe"), (el) => el.getAttribute("sandbox")).join()) == "allow-scripts"
        enter()
        page.keyboard.press("PageDown")
        page.waitFor(() => !document.querySelector(".m-book-foot-line").innerText.includes("· 0%"))
        page.keyboard.press("Control+End")
        isAt("Page 10 (12 of 12) · 100%")
    },
})

feature("the contents lead to their pages, and a link out of the file is asked about", {
    expect() {
        press("[data-book-contents]")
        line("The Lane")
        isAt("Page 1 (3 of 12)")
        page.waitFor(() => document.querySelector(".m-book-chapter").innerText === "The Lane")
        press("[data-book-contents]")
        isDrawn()
        enter()
        page.keyboard.press("Tab")
        page.keyboard.press("Enter")
        page.waitFor(() => document.querySelector(".m-book-address")?.innerText === "https://example.com/lane?from=pdf")
        page.keyboard.press("Escape")
        page.waitFor(() => !document.querySelector(".m-book-address"))
    },
})

feature("words are found in the whole file, and marked by their place in the text", {
    expect() {
        press("[data-book-search]")
        page.fill("[data-book-query] input, input[data-book-query]", "forget its way")
        press(".m-book-ask button")
        page.waitFor(() => document.querySelectorAll("[data-book-find]").length > 10 && document.querySelector(".m-book-panel").innerText.includes("Pages that could not be searched: 1"))
        page.evaluate(() => document.querySelector("[data-book-find='1'] strong").innerText) == "forget its way"
        press("[data-book-find='3']")
        page.waitFor(() => document.querySelector("[data-book-find='3']").getAttribute("aria-current") === "true")
        press("[data-book-search]")
        isIn()
        page.keyboard.press("Control+A")
        page.waitFor(() => { const one = document.querySelector(".m-book-pop [data-book-color=green]"); if (one) one.click(); return !!one })
        press("[data-book-contents]")
        press("[data-book-tab=notes]")
        page.waitFor(() => document.querySelectorAll(".m-book-quote[data-book-color=green]").length > 0)
        press("[data-book-bookmark]")
        page.waitFor(() => document.querySelector("[data-book-bookmark]").getAttribute("aria-pressed") === "true")
    },
})

feature("a file with a password asks for it at each opening, and one that is no PDF is said to be damaged", {
    expect() {
        give(LOCKED)
        open("Text")
        page.waitFor(() => document.querySelector(".m-book-title").innerText === "The Lane")
        open("PDF")
        isSaid("locked with a password")
        page.fill("[data-book-password] input, input[data-book-password]", "wrong")
        press("form.m-book-state button[type=submit]")
        isSaid("That password does not open the file")
        page.fill("[data-book-password] input, input[data-book-password]", "lane")
        press("form.m-book-state button[type=submit]")
        isAt("Page 1 of 1")
        isDrawn()
        // it has fewer pages than the one that was read under its name: that is said, and its contents are there
        page.waitFor(() => document.querySelector(".m-book").innerText.includes("This book changed since you last read it"))
        enter(true)
        page.keyboard.press("Control+A")
        // the words may be marked, but not copied
        page.waitFor(() => !!document.querySelector(".m-book-pop [data-book-color]"))
        page.evaluate(() => !document.querySelector("[data-book-copy]"))
        page.evaluate(() => !JSON.stringify([Object.assign({}, localStorage), Object.assign({}, sessionStorage)]).includes("lane"))
        give("bm8gUERGIGF0IGFsbA==")
        open("Text")
        page.waitFor(() => document.querySelector(".m-book-title").innerText === "The Lane")
        open("PDF")
        isSaid("damaged, or is no PDF")
    },
})
