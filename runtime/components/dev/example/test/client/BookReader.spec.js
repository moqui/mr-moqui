// m-book-reader over the made book of /qapps/gallery/Book, by its keys as a person reads: the text in its frame, the place given out and taken
// again at the opening, a note, a link out of the book, and the search. A page as a hostile book could bring it, not cleaned by the server,
// shows its words and runs nothing.
// Run: moqui test-client example --serve --spec BookReader
const user = params.user ?? "john.doe"
const password = params.password ?? "moqui"

let page

const count = () => page.evaluate(() => document.querySelector(".m-book-foot-line").innerText.replace(/\s+/g, " ").trim())
const isAt = (text) => page.waitFor((text) => document.querySelector(".m-book-foot-line")?.innerText.replace(/\s+/g, " ").includes(text), { arg: text })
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
        page.fill("[data-book-query] input, input[data-book-query]", "twentieth")
        press(".m-book-ask button")
        page.waitFor(() => document.querySelectorAll("[data-book-find]").length === 1)
    },
})

feature("a page that the server had not cleaned shows its words and runs nothing", {
    expect() {
        page.allowProblems(/Content Security Policy/)
        page.evaluate(() => {
            const own = window.fetch
            window.ran = 0
            window.addEventListener("message", () => { window.ran += 1 })
            const text = `<html xmlns="http://www.w3.org/1999/xhtml"><head><title>x</title><script>top.postMessage(1, "*")</script></head>
                <body onload="top.postMessage(1, '*')"><p>Bob wrote these words</p><img src="${location.origin}/none.png" onerror="top.postMessage(1, '*')"/>
                <svg xmlns="http://www.w3.org/2000/svg" onload="top.postMessage(1, '*')"><script>top.postMessage(1, "*")</script></svg>
                <iframe srcdoc="&lt;script&gt;top.postMessage(1, '*')&lt;/script&gt;"></iframe></body></html>`
            window.fetch = (url, more) => String(url).includes("four.xhtml") && String(url).includes("/member?")
                ? Promise.resolve(new Response(text, { headers: { "Content-Type": "application/xhtml+xml" } })) : own(url, more)
            return true
        })
        press("[data-book-tab=contents]")
        page.waitFor(() => { const one = Array.from(document.querySelectorAll(".m-book-line")).find((el) => el.innerText === "The Gate"); if (one) one.click(); return !!one })
        page.waitFor(() => document.querySelector(".m-book-chapter").innerText === "The Gate")
        press("[data-book-bookmark]")
        page.waitFor(() => document.querySelector("[data-book-bookmark]").getAttribute("aria-pressed") === "true")
        press("[data-book-tab=bookmarks]")
        page.waitFor(() => document.querySelector(".m-book-panel-body").innerText.includes("Bob wrote these words"))
        page.evaluate(() => window.ran) == 0
    },
})
