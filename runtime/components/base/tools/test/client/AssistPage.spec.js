// The page as Assist reads and points at it (webroot js/WebrootAssistPage.js, docs/ai/Assist.md "The user's page"), on one
// render of the gallery's List screen: the outline of what the screen has, the names of fields, what is never read (also in
// the menus and dialogs made there, on a vault's path and in a tray), the budget, a page too large to read, the refs after the
// list is drawn again, the pointer, which requests of the server this tab answers, and a go to another screen.
// Run: moqui test-client tools --serve --spec AssistPage
let page, shown // the id of the list's first row: which it is changes with the data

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
    <div data-assist-self="terminal">SEEN-NOT</div><iframe title="A print view" srcdoc="SEEN-NOT"></iframe>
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
        shown = page.evaluate(() => document.querySelector("#m-canvas .tbody .tr a").innerText.trim())
        page.evaluate((html) => {
            const box = document.createElement("div")
            box.id = "ap-added"
            box.innerHTML = html
            document.getElementById("m-canvas").appendChild(box)
            window.read = (options) => moqui.assist.page.outline(Object.assign({ maxChars: 60000 }, options))
            // looks again until the test holds, for five seconds
            window.until = (test, left = 250) => new Promise((resolve) => setTimeout(resolve, 20)).then(() => {
                if (test()) return null
                if (!left) throw new Error("never: " + test)
                return until(test, left - 1)
            })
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
        // the screen's own: a titled box, a heading, fields of Quasar, the list with its header and a row with its link (the
        // first row is whichever enumeration sorts first in the components loaded, so the row's ID is read, not named)
        /\* \[e\d+\] group "Archetype 3\.2 List"/.test(text)
        /\* \[e\d+\] heading "Enumerations" level=5/.test(text)
        /\[e\d+\] combobox "Type" collapsed/.test(text)
        /\[e\d+\] textbox "Description"/.test(text)
        /row ".*ID \| Description.*" header/.test(text)
        new RegExp(`\\* \\[e\\d+\\] row ".*${shown} \\|.*"( \\w+)*(\\n.*){1,3}\\n\\s*\\* \\[e\\d+\\] link "${shown}"`).test(text)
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
            "a part of the page, kept from AI", "a terminal", "a frame \"A print view\""].filter((left) => !text.includes("(left out: ") || !text.includes(left)) == []
        // a whole read within its budget says what it left, and a part is read by its ref
        const short = page.evaluate(() => read({ maxChars: 1500 }).text)
        short.length <= 1600
        /… \d+ more lines in e\d+; read ref e\d+ for more/.test(short)
        const part = page.evaluate(() => read({ ref: refOf('row "'), maxChars: 900 }).text)
        /^\* \[e\d+\] row /.test(part)
        !part.includes("heading")
    },
})

feature("for a picture the tab says what its page looks like, and names an element as another render has it", {
    expect() {
        const said = page.evaluate(() => {
            const assist = moqui.assist
            const ask = (ref) => assist.page.act({ action: "screenshot", ref })
            const links = Array.from(document.querySelectorAll("#m-canvas .tbody .tr a"))
            const second = links.filter((el) => el.textContent.trim() === links[0].textContent.trim())[0]
            const input = document.getElementById("ap-b")
            return Promise.all([ask(), ask(refOf('textbox "City"')), ask("e999999")]).then(([whole, part, gone]) => ({
                whole: whole.view,
                part: part.view.target,
                gone: gone.problem,
                text: JSON.stringify([whole, part]),
                again: assist.page.elementAt(part.view.target) === input,
                row: assist.page.elementAt(assist.page.placeOf(second)) === second,
                none: assist.page.elementAt({ role: "button", name: "Not on this page", nth: 0 }),
            }))
        })
        said.whole.width == 1280
        said.whole.height == 800
        said.whole.state.path == "/apps/gallery/List" || said.whole.state.path == "/qapps/gallery/List"
        said.whole.target == null
        said.part == { role: "textbox", name: "City", nth: 0 }
        said.gone == "gone"
        said.again
        said.row
        said.none == null
        !said.text.includes("SEEN-NOT")
    },
})

feature("a ref stays with its element through a new drawing of the page, and fails clearly once that is gone", {
    expect() {
        const refs = page.evaluate((shown) => {
            const out = { heading: refOf('heading "Enumerations"'), row: refOf(`${shown} |`), gone: refOf("Short lived") }
            const old = document.getElementById("ap-gone")
            // drawn again: another element in its place, with all the same in it
            old.replaceWith(old.cloneNode(true))
            out.again = refOf("Short lived")
            out.same = refOf('heading "Enumerations"') === out.heading
            return out
        }, shown)
        /^e\d+$/.test(refs.row)
        refs.same
        refs.again != refs.gone
        page.evaluate((ref) => read({ ref }).problem, refs.gone) == "gone"
        page.evaluate((ref) => moqui.assist.page.point(ref, "here").then((found) => found.problem), refs.gone) == "gone"
        // the list at its next page: each old ref names what it named, or is gone
        page.evaluate(() => { window.before = read().text; return true })
        page.evaluate(() => { moqui.assist.vm.setUrl("/qapps/gallery/List?pageIndex=1"); return true })
        page.waitFor((shown) => !document.getElementById("m-canvas").innerText.includes(shown), shown)
        page.settle()
        page.evaluate(([ref, shown]) => { const el = moqui.assist.page.elementOf(ref); return !el || !el.textContent.includes(shown) }, [refs.row, shown])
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
            // (the answers alone: an outline asks first what the controls would load)
            assist.call = (name, params) => { if (params.answer) made.push(Object.assign({ name }, params)); return Promise.resolve({}) }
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

// Menus and dialogs are put at the end of the body, away from the place they were made in, which says whether they may be read.
feature("a menu, a select's choices or a dialog is read only when the place it was made in is", {
    expect() {
        const opened = page.evaluate(() => {
            const view = Array.from(document.querySelectorAll("#m-canvas button")).find((one) => /View: list/.test(one.textContent))
            const select = document.querySelector("#m-canvas .q-select")
            const menus = () => Array.from(document.querySelectorAll(".q-menu")).filter((one) => getComputedStyle(one).opacity === "1").length
            const list = (one) => read().text.split("\n").filter((line) => one.test(line)).length
            const out = {}
            // a menu whose button is out of the window closes
            scrollTo(0, 0)
            view.click()
            return until(menus).then(() => {
                out.menu = list(/link "Calendar"/)
                const path = moqui.assist.vm.currentPathList
                // the same page under a vault's path: nothing of it, its menus too
                moqui.assist.vm.currentPathList = ["commons", "Vault"]
                out.vault = read().text
                moqui.assist.vm.currentPathList = path
                // the place it was made in kept from AI
                view.parentElement.setAttribute("data-ai-opt-out", "section")
                out.closed = list(/link "Calendar"/)
                view.parentElement.removeAttribute("data-ai-opt-out")
                // one that no component of the page made
                const stray = document.createElement("div")
                stray.innerHTML = '<div class="q-menu" style="position:fixed;top:0;left:0">SEEN-NOT</div>'
                document.body.appendChild(stray)
                out.stray = read().text
                stray.remove()
                view.click()
                // the focus goes back to where it was as the menu closes
                return until(() => !document.querySelector(".q-menu"))
            }).then(() => {
                // a click on the one that has the focus already may only close it: pressed again when none is there after 400 ms
                document.activeElement.blur()
                const press = (left) => {
                    const end = Date.now() + 400
                    select.querySelector(".q-field__control").click()
                    return until(() => menus() || Date.now() > end)
                        .then(() => (document.querySelector(".q-menu") || !left ? null : press(left - 1)))
                }
                return press(3)
            }).then(() => until(() => menus() && document.querySelectorAll(".q-menu .q-item").length > 5)).then(() => {
                out.choices = document.querySelectorAll(".q-menu .q-item").length
                out.chosen = list(/\] option "/)
                select.parentElement.setAttribute("data-ai-opt-out", "field")
                out.kept = list(/\] option "/)
                select.parentElement.removeAttribute("data-ai-opt-out")
                return out
            })
        })
        opened.menu == 1
        opened.vault == "* (left out: encrypted content)"
        opened.closed == 0
        !opened.stray.includes("SEEN-NOT")
        opened.stray.includes("(left out: a dialog or a menu that is not known to be the page's)")
        opened.choices > 5
        opened.chosen > 5
        opened.kept == 0
    },
})

feature("the screen of a tray is told to the server also after a navigation, and only while it shows", {
    expect() {
        const tray = page.evaluate(() => {
            const vm = moqui.assist.vm
            const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms))
            const told = () => moqui.assist.page.ready(8000).then(() => read().screens)
            const key = vm.trayTabs[0].key
            vm.openTray(key)
            const loaded = () => wait(100).then(() => (read().screens.length ? null : loaded()))
            return loaded().then(told).then((first) => {
                vm.setUrl("/qapps/gallery/Landing")
                return told().then((after) => {
                    // a part whose screen is not known is left out
                    const held = window.held = []
                    const visit = (node) => { if (!node) return; if (Array.isArray(node)) return node.forEach(visit); if (node.component) { const one = node.component; if (one.type.name === "mDynamicContainer" && one.proxy.id === "m-tray-" + key) held.push(one.proxy); visit(one.subTree) } else visit(Array.isArray(node.children) ? node.children : null) }
                    visit(vm.$.subTree)
                    const url = held[0].shownUrl
                    held[0].shownUrl = ""
                    const text = read().text
                    held[0].shownUrl = url
                    vm.closeTray()
                    return wait(50).then(() => ({ path: vm.trayTabs[0].loadUrl.split("?")[0], first, after, text, closed: read().screens }))
                })
            })
        })
        tray.first.map((path) => path.replace("/qapps", "/apps")) == [tray.path.replace("/qapps", "/apps")]
        tray.after == tray.first
        tray.text.includes("(left out: a part whose screen is not known)")
        tray.closed == []
    },
})

feature("a large page says what was not looked at and where, and what follows a long table is read", {
    expect() {
        const large = page.evaluate(() => {
            const box = document.createElement("div")
            let html = "<table><tbody>"
            for (let i = 0; i < 2000; i++) html += "<tr><td>row" + i + "</td><td><a href='/qapps/x'>open" + i + "</a></td></tr>"
            box.innerHTML = html + "</tbody></table><p>After the table</p>"
            document.getElementById("m-canvas").appendChild(box)
            const text = read().text
            box.remove()
            return { rows: (text.match(/\] row "row\d+/g) || []).length, note: (/\((\d+) more here, not looked at/.exec(text) || [])[1], after: /text "After the table"/.test(text) }
        })
        large.rows >= 150
        large.rows + Number(large.note) == 2000
        large.after
    },
})

feature("a go waits for the screen of its path, and leaves a page with unsaved input where it is", {
    expect() {
        const went = page.evaluate(() => {
            const assist = moqui.assist, vm = assist.vm, real = moqui.request
            const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms))
            const go = (more) => assist.page.act(Object.assign({ action: "go", path: "/apps/gallery/Detail", maxChars: 60000 }, more))
            const out = {}
            vm.setUrl("/qapps/gallery/Settings")
            let before = null, name = "", form = null
            return assist.page.ready(8000).then(() => {
                form = assist.gatherForms().find((one) => one.kind === "form" && Object.keys(one.values).some((field) => !/^(moqui|_)/.test(field)))
                name = Object.keys(form.values).find((field) => !/^(moqui|_)/.test(field))
                before = form.vm.fields[name]
                form.vm.fields[name] = "typed"
                return go().then((found) => {
                    out.held = [found.ok, found.problem, (found.forms || []).some((one) => one.includes(name)), vm.currentPath]
                    // the screen tool's navigation stays too, as a chip that leads there
                    assist.applyFollow({ type: "ui.navigate", payload: { path: "/apps/gallery/Detail", title: "Detail" } })
                    out.chip = [vm.currentPath, assist.state.convo.chips.length, assist.state.convo.followHeld]
                    // what Assist filled is not the user's to lose
                    assist.page.filled(form.vm, name)
                    out.filled = assist.page.unsaved().length
                    form.vm.fields[name] = before
                })
            }).then(() => {
                // a menu that is slow to answer leaves the old screen in place meanwhile
                moqui.request = function (url) { const args = arguments; return /menuData/.test(String(url)) ? wait(350).then(() => real.apply(moqui, args)) : real.apply(moqui, args) }
                const reading = go()
                return wait(200).then(() => { out.meanwhile = assist.page.screen(); return reading })
            }).then((found) => {
                moqui.request = real
                assist.state.convo.chips = []
                Object.assign(out, { ok: found.ok, old: /Archetype 3\.9 Settings/.test(found.text), detail: /Archetype 3\.3 Detail/.test(found.text) })
                return out
            })
        })
        went.held == [false, "unsaved", true, "/apps/gallery/Settings"]
        went.chip == ["/apps/gallery/Settings", 1, true]
        went.filled == 0
        went.meanwhile == ""
        went.ok
        !went.old
        went.detail
    },
})

feature("a pointer does not move the page while the user works on it", {
    expect() {
        const busy = page.evaluate(() => {
            const page = moqui.assist.page
            const box = document.createElement("div")
            box.innerHTML = "<div style='height:4000px'></div><button>Far away</button>"
            document.getElementById("m-canvas").appendChild(box)
            const ref = refOf("Far away"), from = scrollY
            const scrolling = page.point(ref, "Here")
            document.body.dispatchEvent(new WheelEvent("wheel", { bubbles: true }))
            return scrolling.then((stopped) => {
                const out = { scrolling: stopped.problem, marks: document.querySelectorAll(".m-assist-point-ring").length }
                scrollTo(0, from)
                document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "a", bubbles: true }))
                return page.point(ref, "Here").then((typing) => {
                    Object.assign(out, { typing: typing.problem, stayed: scrollY === from })
                    box.remove()
                    return out
                })
            })
        })
        busy == { scrolling: "busy", marks: 0, typing: "busy", stayed: true }
    },
})

// A screen of the test's own in the place of the page's, so that its dialogs and menus are the page's: what is kept from AI is
// kept from the outline and from the state of the page that goes with each turn alike.
feature("what is kept from AI is in neither the outline nor the page's state, in a dialog or a menu of its place too", {
    expect() {
        const kept = page.evaluate(() => {
            const assist = moqui.assist, vm = assist.vm
            // the one dialog or menu open is seen with the words in it: what the outline leaves out was there to read
            const seen = (popup, words) => until(() => {
                const all = document.querySelectorAll(popup)
                return all.length === 1 && getComputedStyle(all[0]).opacity === "1" && all[0].innerText.includes(words)
            })
            const gone = (el) => until(() => !document.querySelector(el))
            const drawn = (id, value) => until(() => { const el = document.getElementById(id); return el && el.value === value })
            const form = (name, field) => '<m-form name="' + name + '" id="' + name + '" action="x" :fields-initial="{' + field + ": ''}" + '" v-slot:default="f"><input name="' + field + '" id="' + name + "_" + field +
                '" aria-label="' + field + '" v-model="f.fields.' + field + '"></m-form>'
            const screen = Vue.markRaw({ name: "ApScreen", data: () => ({ own: false, plain: false, marked: false, v: null, w: null }), mounted() { window.ap = this }, template: '<div>' +
                '<div data-ai-opt-out="section"><q-dialog v-model="own" transition-duration="0"><q-card>SEEN-NOT' + form("Withdraw", "reason") + '</q-card></q-dialog></div>' +
                '<q-dialog v-model="marked" transition-duration="0" data-ai-opt-out="section"><q-card>SEEN-NOT</q-card></q-dialog>' +
                '<q-dialog v-model="plain" transition-duration="0"><q-card><p>Plain dialog</p>' + form("Plain", "subject") +
                    '<div data-ai-opt-out="field" data-ai-field="grade"><q-select ref="off" transition-duration="0" v-model="v" :options="[\'SEEN-NOT 1\', \'SEEN-NOT 2\']" label="Grade"></q-select></div>' +
                    '<q-select ref="on" transition-duration="0" v-model="w" :options="[\'Fine 1\', \'Fine 2\']" label="Okay"></q-select></q-card></q-dialog>' +
                '<m-dynamic-dialog id="ApDynamic" url="/apps/gallery/Detail" button-text="Look at it" title="Look"></m-dynamic-dialog>' +
                '<div data-ai-name="pay">Pay</div>' + form("ChangePassword", "code") + form("Country", "code") + '</div>' })
            const level = vm.activeSubscreens[vm.currentPathList.length - 1], before = level.activeComponent, parameters = vm.currentParameters
            const text = () => read().text
            const state = () => JSON.stringify(assist.currentPageState())
            const out = {}
            level.activeComponent = screen
            level.useKey++
            vm.currentParameters = { pay: "SEEN-NOT", pay_op: "SEEN-NOT", country: "CA" }
            const button = () => Array.from(document.querySelectorAll("#m-canvas button")).some((one) => /Look at it/.test(one.textContent))
            return drawn("Country_code", "").then(() => until(button)).then(() => {
                const type = (name, field, value) => { moqui.screenForms.find((one) => (one.$attrs.id || "") === name).fields[field] = value }
                out.button = /button "Look at it"/.test(text())
                type("ChangePassword", "code", "SEEN-NOT")
                type("Country", "code", "CA-7")
                return drawn("ChangePassword_code", "SEEN-NOT").then(() => drawn("Country_code", "CA-7")).then(() => {
                    out.codes = [/left out: field "code", a secret/.test(text()), /textbox "code" value="CA-7"/.test(text())]
                    out.parameters = assist.currentPageState().parameters
                    out.state = state()
                    out.fill = ["ChangePassword", "Country"].map((name) => assist.follow.locate({ scope: "page", form: name, field: "code" }, assist.gatherForms(), assist.secretFields()).reason || "ok")
                    ap.own = true
                    return drawn("Withdraw_reason", "").then(() => seen(".q-dialog__inner", "SEEN-NOT"))
                }).then(() => {
                    type("Withdraw", "reason", "SEEN-NOT")
                    return drawn("Withdraw_reason", "SEEN-NOT")
                }).then(() => {
                    out.own = [document.querySelector(".q-dialog").innerText.includes("SEEN-NOT"), text().includes("SEEN-NOT"), state().includes("SEEN-NOT")]
                    out.ownFill = assist.follow.locate({ scope: "dialog", form: "Withdraw", field: "reason" }, assist.gatherForms(), assist.secretFields()).reason
                    ap.own = false
                    ap.marked = true
                    return gone("#Withdraw_reason").then(() => seen(".q-dialog__inner", "SEEN-NOT"))
                }).then(() => {
                    out.marked = text().includes("SEEN-NOT")
                    ap.marked = false
                    ap.plain = true
                    return seen(".q-dialog__inner", "Plain dialog")
                }).then(() => {
                    type("Plain", "subject", "for all")
                    return drawn("Plain_subject", "for all")
                }).then(() => {
                    out.plain = [/Plain dialog/.test(text()), state().includes("for all")]
                    ap.$refs.off.showPopup()
                    return seen(".q-menu", "SEEN-NOT 2")
                }).then(() => {
                    out.off = [document.querySelectorAll(".q-menu .q-item").length, text().includes("SEEN-NOT")]
                    ap.$refs.off.hidePopup()
                    return gone(".q-menu")
                }).then(() => { ap.$refs.on.showPopup(); return seen(".q-menu", "Fine 2") }).then(() => {
                    out.on = /option "Fine 2"/.test(text())
                    // an edit in the screen is not begun over what the user typed, and one that began is given back to the run
                    const call = assist.call, made = []
                    assist.call = (name, params) => { made.push(name + " " + (params.abandoned ? "abandoned" : params.decision)); return Promise.resolve({}) }
                    const convo = assist.state.convo
                    return assist.decide({ approvalId: "A1" }, "edit").then(() => {
                        out.edit = [made.length, /not saved/.test(assist.state.error)]
                        convo.handoffs.H1 = { handoffId: "H1", status: "watching" }
                        assist.applyFollow({ type: "ui.navigate", payload: { path: "/apps/gallery/Detail", handoffId: "H1" } })
                        out.handoff = made
                        assist.call = call
                        delete convo.handoffs.H1
                        Object.assign(assist.state, { error: "" })
                        Object.assign(convo, { chips: [], followHeld: false })
                        level.activeComponent = before
                        level.useKey++
                        vm.currentParameters = parameters
                        return out
                    })
                })
            })
        })
        kept.button
        kept.codes == [true, true]
        kept.parameters == { country: "CA" }
        !kept.state.includes("SEEN-NOT")
        kept.state.includes("CA-7")
        kept.fill == ["secret", "ok"]
        kept.own == [true, false, false]
        kept.ownFill == "aiOff"
        !kept.marked
        kept.plain == [true, true]
        kept.off == [2, false]
        kept.on
        kept.edit == [0, true]
        kept.handoff == ["submitted abandoned"]
    },
})
