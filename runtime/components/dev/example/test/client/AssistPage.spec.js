// The page as Assist reads and points at it (webroot js/WebrootAssistPage.js, docs/ai/Assist.md "The user's page"), on one
// render of the gallery's List screen: the outline of what the screen has, the names of fields, what is never read, the
// budget, the refs after the list is drawn again, the pointer, and which requests of the server this tab answers.
// Run: moqui test-client example --serve --spec AssistPage
let page

// what the test adds to the screen: fields named in each way, and all that is out of reach, each with SEEN-NOT in its text
const ADDED = `
    <label for="ap-a">Street name</label><input id="ap-a" value="Main 1">
    <label>City <input id="ap-b" value="Springfield"></label>
    <span id="ap-l">Postal code</span><input aria-labelledby="ap-l" value="12345">
    <input placeholder="Search words"><input title="Nickname" required>
    <textarea aria-label="Notes">Two
lines</textarea>
    <button><i class="q-icon" aria-hidden="true">sym_o_print</i></button>
    <p>Ship it <b>today</b>, please.</p>
    <input type="password" aria-label="Sign-in" value="SEEN-NOT"><input name="apiToken" aria-label="Integration" value="SEEN-NOT">
    <input aria-label="Card security code" value="SEEN-NOT"><input autocomplete="one-time-code" aria-label="Code" value="SEEN-NOT"><input type="hidden" value="SEEN-NOT">
    <div data-ai-opt-out="field" data-ai-field="salary"><input aria-label="Salary" value="SEEN-NOT"></div>
    <div data-ai-opt-out="section" style="display:contents"><button id="ap-off">SEEN-NOT</button></div>
    <div data-ai-sealed>SEEN-NOT</div><div data-assist-self="terminal">SEEN-NOT</div><iframe title="A print view" srcdoc="SEEN-NOT"></iframe>
    <div style="display:none">SEEN-NOT</div><div style="visibility:hidden">SEEN-NOT</div><div style="opacity:0">SEEN-NOT</div>
    <div style="position:absolute;left:-9999px">SEEN-NOT</div><div class="m-visually-hidden">SEEN-NOT</div><div aria-hidden="true">SEEN-NOT</div>
    <button id="ap-gone">Short lived</button>`

spec({
    setupSpec() {
        login("john.doe", "moqui")
        page = browser.newPage({ user: "john.doe", password: "moqui", viewport: { width: 1280, height: 800 }, reducedMotion: "reduce", timeout: 30 })
        page.allowProblems(/userPhoto\?userId=/)
        page.goto("/qapps/gallery/List")
        page.waitFor(() => !!(window.moqui && moqui.assist && moqui.assist.vm) && document.querySelectorAll("#m-canvas .tbody .tr").length > 5)
        page.settle()
        page.evaluate((html) => {
            const box = document.createElement("div")
            box.id = "ap-added"
            box.innerHTML = html
            document.getElementById("m-canvas").appendChild(box)
            window.read = (options) => moqui.assist.page.outline(Object.assign({ maxChars: 60000 }, options))
            window.refOf = (words) => (read().text.split("\n").find((line) => line.includes(words)) || "").replace(/^.*\[(e\d+)\].*$/, "$1")
            return true
        }, ADDED)
    },
})

feature("the outline has what the screen shows, by role and name, and nothing that is out of reach", {
    expect() {
        const found = page.evaluate(() => read())
        const text = found.text
        found.ok
        // the screen's own: a titled box, a heading, fields of Quasar, the list with its header and a row with its link
        /\* \[e\d+\] group "Archetype 3\.2 List"/.test(text)
        /\* \[e\d+\] heading "Enumerations" level=5/.test(text)
        /\[e\d+\] combobox "Type" collapsed/.test(text)
        /\[e\d+\] textbox "Description"/.test(text)
        /row ".*ID \| Description.*" header/.test(text)
        /\* \[e\d+\] row ".*AgsfA2a \| A2A \|.*"( \w+)*(\n.*){1,3}\n\s*\* \[e\d+\] link "AgsfA2a"/.test(text)
        // the header and the page's 20 rows, those under the window with no mark
        text.split("\n").filter((line) => /\] row /.test(line)).length == 21
        /^\s+\[e\d+\] row /m.test(text)
        // no icon's name is text, and a button with an icon alone is named by it
        !/sym_o_|expand_more/.test(text)
        /button "icon print"/.test(text)
        // names: a label for it, around it, by id, the placeholder, the title
        /textbox "Street name" value="Main 1"/.test(text)
        /textbox "City" value="Springfield"/.test(text)
        /textbox "Postal code" value="12345"/.test(text)
        /textbox "Search words"/.test(text)
        /textbox "Nickname" required/.test(text)
        /textbox "Notes" value="Two lines"/.test(text)
        /text "Ship it today, please\."/.test(text)
        // out of reach: named, never read
        !text.includes("SEEN-NOT")
        ["\"Sign-in\", a secret", "\"Integration\", a secret", "\"Card security code\", a secret", "\"Code\", a secret", "field salary, kept from AI",
            "a part of the page, kept from AI", "encrypted content", "a terminal", "a frame \"A print view\""].filter((left) => !text.includes("(left out: ") || !text.includes(left)) == []
        // a whole read within its budget says what it left, and a part is read by its ref
        const short = page.evaluate(() => read({ maxChars: 1500 }).text)
        short.length <= 1600
        /… \d+ more lines in e\d+; read ref e\d+ for more/.test(short)
        const part = page.evaluate(() => read({ ref: refOf('row "'), maxChars: 900 }).text)
        /^\* \[e\d+\] row /.test(part)
        !part.includes("heading")
    },
})

feature("a ref stays with its element through a new drawing of the page, and fails clearly once that is gone", {
    expect() {
        const refs = page.evaluate(() => {
            const out = { heading: refOf('heading "Enumerations"'), row: refOf("AgsfA2a | A2A"), gone: refOf("Short lived") }
            const old = document.getElementById("ap-gone")
            // drawn again: another element in its place, with all the same in it
            old.replaceWith(old.cloneNode(true))
            out.again = refOf("Short lived")
            out.same = refOf('heading "Enumerations"') === out.heading
            return out
        })
        refs.same
        refs.again != refs.gone
        page.evaluate((ref) => read({ ref }).problem, refs.gone) == "gone"
        page.evaluate((ref) => moqui.assist.page.point(ref, "here").then((found) => found.problem), refs.gone) == "gone"
        // the list at its next page: each old ref names what it named, or is gone
        page.evaluate(() => { window.before = read().text; return true })
        page.evaluate(() => { moqui.assist.vm.setUrl("/qapps/gallery/List?pageIndex=1"); return true })
        page.waitFor(() => !/AgsfA2a/.test(document.getElementById("m-canvas").innerText))
        page.settle()
        page.evaluate((ref) => { const el = moqui.assist.page.elementOf(ref); return !el || !/AgsfA2a/.test(el.textContent) }, refs.row)
        page.evaluate(() => read().text.match(/\[e\d+\]/g).every((ref) => !!moqui.assist.page.elementOf(ref)))
        // a page loaded again goes on counting, so a ref of before never names another element
        page.evaluate(() => Number(sessionStorage.getItem("moqui.assist.pageRef")) > 100)
    },
})

feature("the pointer marks an element without the focus, and the user's click takes it away with nothing left", {
    expect() {
        const shown = page.evaluate(() => {
            const field = document.querySelector("#m-canvas input:not([type=hidden])")
            field.focus()
            const last = read().text.split("\n").filter((line) => /\] row /.test(line)).pop().replace(/^.*\[(e\d+)\].*$/, "$1")
            return moqui.assist.page.point(last, "The last one").then((found) => new Promise((resolve) => setTimeout(() => {
                const ring = document.querySelector(".m-assist-point-ring").getBoundingClientRect()
                const row = moqui.assist.page.elementOf(last).getBoundingClientRect()
                resolve({ ok: found.ok, text: found.text, words: document.querySelector(".m-assist-point-tag").textContent, arrow: !!document.querySelector(".m-assist-point-arrow svg"),
                    live: document.querySelector("[aria-live].m-visually-hidden[data-assist-self]").textContent, focused: document.activeElement === field,
                    over: Math.abs(ring.top + 4 - row.top) < 3 && ring.bottom <= innerHeight, takes: getComputedStyle(document.querySelector(".m-assist-point")).pointerEvents })
            }, 200)))
        })
        shown.ok
        /^shown to the user: \[e\d+\] row "/.test(shown.text)
        shown.words.endsWith("The last one")
        shown.arrow
        /points at .*: The last one$/.test(shown.live)
        shown.focused
        shown.over
        shown.takes == "none"
        // the layer is Assist's own: not in the next outline
        !page.evaluate(() => read().text).includes("The last one")
        page.evaluate(() => { document.body.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true })); return document.querySelectorAll('[class*="m-assist-point"], [aria-live][data-assist-self]').length }) == 0
        // out of reach, and not shown
        page.evaluate(() => {
            const box = document.createElement("div")
            box.innerHTML = '<button id="ap-x">Soon hidden</button><button id="ap-y">Soon kept</button>'
            document.getElementById("m-canvas").appendChild(box)
            const refs = [refOf("Soon hidden"), refOf("Soon kept")]
            document.getElementById("ap-x").style.display = "none"
            document.getElementById("ap-y").setAttribute("data-ai-opt-out", "field")
            return Promise.all(refs.map((ref) => moqui.assist.page.point(ref, ""))).then((found) => found.map((one) => one.problem))
        }) == ["hidden", "closed"]
    },
})

feature("a request is answered while the run waits on it and for the page it was made for, and moves nothing once it is over", {
    expect() {
        const answers = page.evaluate(() => {
            const assist = moqui.assist
            const convo = assist.state.convo
            const call = assist.call
            const made = []
            assist.call = (name, params) => { made.push(Object.assign({ name }, params)); return Promise.resolve({}) }
            const request = (id, payload, change) => {
                const event = { seq: 5, type: "page.request", payload: Object.assign({ requestId: id, clientId: assist.clientId, contextVersion: convo.contextVersion }, payload) }
                convo.runs.R1 = Object.assign({ state: "TASK_STATE_INPUT_REQUIRED", pauseKind: "AgpsPage", pauseRef: id }, change)
                return assist.page.answer("R1", event)
            }
            const mine = (clientId, seq) => assist.page.mine({ floor: { R1: 4 } }, "R1", { seq, payload: { clientId } }, assist.ctx())
            const at = location.pathname + location.search
            return request("q1", { action: "read", maxChars: 800 })
                // over: no answer came in time, so a go of then does not move the page now
                .then(() => request("q2", { action: "go", path: "/apps/gallery/Detail" }, { pauseRef: "q3" }))
                // of the page before this one
                .then(() => request("q4", { action: "go", path: "/apps/gallery/Detail", contextVersion: -1 }))
                .then(() => { assist.state.followOn = false; return request("q5", { action: "point", ref: "e1" }) })
                .then(() => { assist.state.followOn = true; return request("q6", { action: "go", path: "https://evil.example/apps" }) })
                .then(() => {
                    assist.call = call
                    delete convo.runs.R1
                    return { made: made.map((one) => [one.name, one.requestId, one.answer.ok, one.answer.problem || ""].join(" ")), read: made[0].answer, stayed: at === location.pathname + location.search,
                        mine: [mine(assist.clientId, 5), mine("another-tab", 5), mine(assist.clientId, 4)] }
                })
        })
        answers.made == ["page q1 true ", "page q4 false failed", "page q5 false off", "page q6 false path"]
        answers.read.path == "/apps/gallery/List"
        answers.read.text.length < 900
        answers.stayed
        // this tab's, and not one of before it was loaded
        answers.mine == [true, false, false]
    },
})
