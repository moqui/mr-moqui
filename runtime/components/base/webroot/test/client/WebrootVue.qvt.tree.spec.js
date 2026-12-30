// The moves in a tree (form-list view-tree, m-list-tree; docs/ui/Qvt-Client.md, "The changes of the lanes and of a tree"): changes of the
// list's queue, as those of the lanes are (WebrootVue.qvt.lanes.spec.js), and the parts of the page they have in common.
spec({ server: false, timeout: 60, setupSpec() { openPage() } })

let shared = null
const lanesPage = (kind) => {
    shared.setViewport(1100, 700)
    if (typeof kind === "object") shared.evaluate((more) => written(more), kind)
    else shared.evaluate((name) => begin(name), kind || "")
    shared.waitFor(() => !!document.querySelector("[data-lane-step], [data-tree-key]"))
    return shared
}
function openPage() {
    const page = shared = browser.newPage({ settleAfterAction: false })
    page.setContent(`<!doctype html><html><head><link rel="stylesheet" href="/libs/quasar/quasar.prod.css"><link rel="stylesheet" href="/css/WebrootVue.qvt.css">
        <style>.q-icon{width:1em;overflow:hidden}</style></head><body><div id="app"></div>
        <script src="/libs/vue/vue.global.prod.js"></script><script src="/libs/quasar/quasar.umd.prod.js"></script>
        <script src="/js/MoquiLib.js"></script><script src="/js/WebrootWatch.js"></script><script src="/js/WebrootVue.qvt.js"></script><script src="/files/component/webroot/test/client/pages/WebrootVue.qvt.lanes.list.js"></script></body></html>`)
    page.waitFor(() => !!window.begin)
}

// what the user sees of written(), with what was posted: the rows, the one with the focus, and each move as its row, version, parent and row before
const told = () => shared.evaluate(() => ({ rows: tree(), focus: document.activeElement.dataset.treeKey || "",
    sent: sent.map(({ params }) => [params.id, params.hash, params.up, params.previousSiblingId].filter((part) => part).join(" ")) }))
const press = (id, keys) => {
    shared.evaluate((key) => { document.querySelector(`[data-tree-key="${key}"], [data-lane-step="${key}"]`).focus(); return true }, id)
    shared.press(keys)
}
const answer = (ok) => { shared.evaluate((good) => { held[held.length - 1](good); return true }, ok); shared.waitFor(() => loads.length === 1) }

feature("a tree's moves show at once and are posted one after another, each from the list as it is; a row keeps the focus and what is typed in it", {
    expect() {
        const page = lanesPage({ view: "tree" })
        press("d", "Alt+ArrowUp")
        page.press("Alt+ArrowUp")
        assert.deepEqual(told(), { rows: "a1 d1 b1 c1", focus: "d", sent: ["d 1 b"] })
        // typed in a row that has another number once the list is read, and the cursor in the text
        page.locator("form[name=Tree_t2] input").fill("Call them")
        page.evaluate(() => { document.activeElement.setSelectionRange(4, 4); return true })
        const typed = () => page.evaluate(() => { const { name, form, selectionStart, value } = document.activeElement
            return [name && form.getAttribute("name"), selectionStart, value].concat(moqui.screenForms.filter((one) => one.$el.isConnected && one.fields.note).map((one) => one.fields.id + one.fields.hash)).join(" ") })
        answer(true)
        page.evaluate(() => load(["a", "b", "d", "c"]))
        page.waitFor(() => sent.length === 2 && document.activeElement.name === "note")
        assert.deepEqual([told().rows, told().sent[1], typed()], ["a1 d1 b1 c1", "d 2 a", "Tree_t3 4 Call them c2"])
        answer(true)
        page.evaluate(() => load(["a", "d", "b", "c"]))
        page.waitFor(() => document.activeElement.name === "note")
        // the page loads once nobody is in a field, with the row that has the focus and the text where they were
        press("d", "ArrowDown")
        page.waitFor(() => asked.length === 3)
        page.evaluate(() => load(["a", "d", "b", "c"]))
        page.waitFor(() => vm.page === 1 && document.activeElement.dataset.treeKey === "b")
        assert.deepEqual([page.evaluate(() => asked), typed().split(" ").pop()], [["rows", "rows", "page"], "c4"])
    },
})

feature("a tree's refused move goes back with the one that waits behind it, and goes when it is made again, since the list was read; another tree of the page posts what was saved in the first", {
    expect() {
        const page = lanesPage({ view: "tree", lists: ["Tree", "Other"] })
        press("a", "Alt+ArrowDown")
        page.press("Alt+ArrowDown")
        page.allowProblems(/Not there/)
        answer(false)
        page.waitFor(() => document.body.innerText.includes("Changes not saved: 2"))
        assert.deepEqual(told(), { rows: "a1 b1 c1 d1", focus: "a", sent: ["a 1 b"] })
        page.evaluate(() => load(["a", "b", "c", "d"]))
        page.press("Alt+ArrowDown")
        page.waitFor(() => sent.length === 2)
        answer(true)
        page.evaluate(() => { document.querySelector("#Other_views [data-tree-key=d]").focus(); return true })
        page.press("Alt+ArrowUp")
        assert.equal(told().sent.length, 2)
        page.evaluate(() => load(["b", "a", "c", "d"]))
        page.waitFor(() => sent.length === 3)
        assert.deepEqual([page.evaluate(() => tree("Other")), told().sent.slice(1)], ["b1 d1 a1 c1", ["a 2 b", "d 3 b"]])
    },
})

feature("a tree whose rows come as they open keeps them while it is read again, and moves the next once its level is there; a tree made anew has the move", {
    expect() {
        const page = lanesPage({ view: "tree", deep: true, rows: ["a", "b", "a1 a", "a2 a", "a3 a"].map((text) => ({ id: text.split(" ")[0], up: text.split(" ")[1] || "", name: text })) })
        press("a", "ArrowRight")
        page.waitFor(() => loads.length === 1)
        page.evaluate(() => load(["a", "b", "a1", "a2", "a3"]))
        page.waitFor(() => !!document.querySelector("[data-tree-key=a3]"))
        press("a3", "Alt+ArrowUp")
        page.press("Alt+ArrowUp")
        assert.deepEqual(told(), { rows: "a1 a32 a12 a22 b1", focus: "a3", sent: ["a3 1 a a1"] })
        answer(true)
        page.evaluate(() => load(["a", "b", "a1", "a3", "a2"]))
        page.waitFor(() => loads.length === 1)
        assert.deepEqual([told().rows, told().sent.length, page.evaluate(() => asked)], ["a1 a32 a12 a22 b1", 1, ["under a", "rows", "under a"]])
        page.evaluate(() => load(["a", "b", "a1", "a3", "a2"]))
        page.waitFor(() => sent.length === 2)
        assert.deepEqual(told(), { rows: "a1 a32 a12 a22 b1", focus: "a3", sent: ["a3 1 a a1", "a3 3 a"] })
        page.evaluate(() => { vm.page++; return true })
        page.waitFor(() => loads.length === 1)
        page.evaluate(() => { held[1](true); return true })
        page.waitFor(() => asked.slice(3).join() === "under a,rows")
    },
})

feature("keys pressed while the rows of a level are asked for wait their turn, and a parent closed by then has its rows read before each move; with no URL for them the page has all there are", {
    expect() {
        const row = (text) => ({ id: text.split(" ")[0], up: text.split(" ")[1] || "", name: text })
        const page = lanesPage({ view: "tree", deep: true, rows: ["p", "b", "c", "p1 p", "p2 p"].map(row) })
        press("p", "ArrowDown")
        for (const keys of ["Tab", "Alt+ArrowUp", "ArrowDown"]) page.press(keys)
        assert.deepEqual([told().rows, page.evaluate(() => asked)], ["p1 b1 c1", ["under p"]])
        page.evaluate(() => load())
        page.waitFor(() => tree() === "p1 p12 b2 p22 c1")
        assert.deepEqual(told(), { rows: "p1 p12 b2 p22 c1", focus: "p2", sent: ["b 1 p p2"] })
        press("c", "ArrowUp")
        page.press("ArrowDown")
        page.press("Tab")
        press("p", "ArrowLeft")
        const next = (ids) => {
            answer(true)
            page.evaluate((all) => { vm.rows.find((one) => one.id === "b").up = "p"; return load(all) }, ids)
            page.waitFor(() => loads.length === 1)
            page.evaluate(() => load())
        }
        next(["p", "c", "p1", "p2", "b"])
        page.waitFor(() => sent.length === 2)
        next(["p", "c", "p1", "b", "p2"])
        page.waitFor(() => sent.length === 3)
        assert.deepEqual(told(), { rows: "p1", focus: "p", sent: ["b 1 p p2", "b 2 p p1", "c 3 p p2"] })
        lanesPage({ view: "tree", rows: ["a", "b", "a1 a"].map(row) })
        press("a1", "ArrowDown")
        page.press("Tab")
        page.waitFor(() => sent.length === 1)
        assert.deepEqual(told(), { rows: "a1 a12 b2", focus: "b", sent: ["b 1 a a1"] })
    },
})

feature("a move whose level is not answered is given up in the end, and keys on another row do not wait for it; one whose new parent is gone is given up; another view opens once a move that waits is made", {
    expect() {
        const begun = (rows) => lanesPage({ view: "tree", deep: true, rows: rows.map((text) => ({ id: text.split(" ")[0], up: text.split(" ")[1] || "", name: text })) })
        const page = begun(["p", "b", "c", "p1 p"])
        // the long waits come when the case says so, and the messages are kept
        page.evaluate(() => {
            const [set, tell] = [window.setTimeout, moqui.notifyMessages]
            Object.assign(window, { late: {}, lost: [], inTime: () => { window.setTimeout = set; return true }, untold: () => { moqui.notifyMessages = tell; return true } })
            window.setTimeout = (run, ms, ...given) => { if (!(ms >= 1000)) return set(run, ms, ...given); late[ms] = () => run(...given); return 0 }
            moqui.notifyMessages = (list) => lost.push(...(list || []).map((one) => one.message))
            return true
        })
        const givenUp = (count, rows, moved) => {
            page.waitFor(() => lost.length === 1)
            assert.deepEqual([page.evaluate(() => lost.pop()), told().rows, told().sent], ["Changes not saved: " + count, rows, moved])
        }
        press("b", "Tab")
        page.evaluate(() => { late[1000](); return true })
        page.waitFor(() => !!document.querySelector(".m-lanes-saving"))
        press("c", "ArrowUp")
        assert.equal(told().focus, "b")
        page.evaluate(() => { late[10000](); return true })
        givenUp(1, "p1 b1 c1", [])
        page.waitFor(() => !document.querySelector(".m-lanes-saving"))
        page.evaluate(() => inTime())
        // the row above goes while the list is read
        begun(["a", "b", "c", "d", "e", "b1 b"])
        press("e", "Alt+ArrowUp")
        press("c", "Tab")
        page.evaluate(() => { held[0](true); return true })
        page.waitFor(() => loads.length === 2)
        page.evaluate(() => { vm.version++; vm.rows = ["a", "c", "e", "d"].map((id) => vm.rows.find((row) => row.id === id)); loads.pop()(true); return true })
        page.waitFor(() => tree() === "a1 c1 e1 d1")
        page.evaluate(() => load())
        givenUp(1, "a1 c1 e1 d1", ["e 1 c"])
        // the page is made anew: the rows are as they were read, and what waited is given up
        begun(["p", "b", "c", "p1 p"])
        press("b", "Tab")
        page.press("Alt+ArrowUp")
        page.evaluate(() => { vm.page++; return true })
        page.evaluate(() => load())
        givenUp(2, "p1 b1 c1", [])
        page.evaluate(() => untold())
        // the view picked last opens, after the move
        begun(["p", "b", "c", "p1 p"])
        press("b", "Tab")
        for (const view of ["list", "tree", "list"]) page.locator(`.m-list-views-toggle [data-view=${view}]`).click()
        assert.equal(told().rows, "p1 b1 c1")
        page.evaluate(() => load())
        page.waitFor(() => !document.querySelector("[data-tree-key]"))
        assert.deepEqual(told().sent, ["b 1 p p1"])
    },
})

feature("a dialog of a row or a step stays open while the list is read again; lanes alone in a dialog are read with it", {
    expect() {
        for (const view of ["tree", "lanes"]) {
            const page = lanesPage({ view })
            press("d", "Alt+ArrowUp")
            page.locator("[data-dialog-id=More_t2]").click()
            page.waitFor(() => !!document.querySelector(".q-dialog .more"))
            answer(true)
            page.evaluate(() => load(["a", "b", "d", "c"]))
            page.waitFor(() => !document.querySelector(".m-list-views-content[aria-busy]"))
            assert.equal(page.evaluate(() => document.querySelector(".q-dialog .more").innerText), "Orders", view)
        }
        const page = lanesPage("alone")
        press("d", "Alt+ArrowUp")
        page.press("Alt+ArrowUp")
        page.evaluate(() => { held[0](true); return true })
        page.waitFor(() => sent.length === 2)
        assert.deepEqual(page.evaluate(() => asked), ["Dialog"])
    },
})

feature("a form refused in a dialog out of a row's menu has that dialog load again, alone, with the present version and its text", {
    expect() {
        const page = lanesPage({ view: "tree" })
        page.locator("form[name=Tree_t0] .q-btn-dropdown").click()
        page.locator(".q-menu button").click()
        page.locator("form[name=Edit] input").fill("Call them")
        // the version is another once the dialog is there
        page.evaluate(() => { document.querySelector("[data-tree-key=d]").dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowUp", altKey: true, bubbles: true })); return true })
        page.waitFor(() => sent.length === 1)
        answer(true)
        page.evaluate(() => load(["a", "b", "d", "c"]))
        page.press("Enter")
        page.waitFor(() => sent.length === 2)
        page.allowProblems(/Not there/)
        page.evaluate(() => { held[1](false); return true })
        page.waitFor(() => loads.length === 1)
        page.evaluate(() => load(["a", "b", "d", "c"]))
        const edits = () => moqui.screenForms.filter((form) => form.$el.isConnected && form.$attrs.name === "Edit").map((form) => form.fields.version + " " + form.fields.note).join()
        page.waitFor(() => moqui.screenForms.some((form) => form.$el.isConnected && form.$attrs.name === "Edit" && form.fields.version === "3"))
        assert.deepEqual([page.evaluate(edits), page.evaluate(() => asked)], ["3 Call them", ["rows", "rows"]])
    },
})

feature("a dialog of a row's menu opened while a move is on its way has the version from after it, and asks for its screen once", {
    expect() {
        const page = lanesPage({ view: "tree" })
        press("d", "Alt+ArrowUp")
        page.waitFor(() => sent.length === 1)
        page.locator("form[name=Tree_t0] .q-btn-dropdown").click()
        page.locator(".q-menu button").click()
        page.waitFor(() => !!document.querySelector(".q-dialog"))
        answer(true)
        page.evaluate(() => load(["a", "b", "d", "c"]))
        const forms = () => moqui.screenForms.filter((form) => form.$el.isConnected && form.$attrs.name === "Edit").map((form) => form.fields.version)
        page.waitFor(() => moqui.screenForms.some((form) => form.$el.isConnected && form.$attrs.name === "Edit"))
        assert.deepEqual([page.evaluate(forms), page.evaluate(() => document.querySelectorAll(".q-menu").length)], [["2"], 1])
    },
})

feature("the ? list has the keys that move a row of a tree or a card of the lanes, while the page shows one", {
    expect() {
        const keys = () => {
            moqui.keymap.screenDoc = document
            return moqui.keymap.describe().filter((entry) => ["tree", "lanes"].includes(entry.scope)).map((entry) => entry.scope + " " + entry.keys.split("  ")[0])
        }
        assert.deepEqual(lanesPage({ view: "tree" }).evaluate(keys), ["tree Alt+↑", "tree Tab"])
        assert.deepEqual(lanesPage({ view: "lanes" }).evaluate(keys), ["lanes M", "lanes Alt+↑ ↓ ← →"])
    },
})
