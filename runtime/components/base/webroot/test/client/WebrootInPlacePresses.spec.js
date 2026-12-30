/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// The presses in a page that is updated in place (moqui.inPlace; docs/ui/Qvt-Client.md, Pages updated in place): a click, a key and a drag are for the
// record they were meant for, whatever is drawn meanwhile. The page is that of WebrootInPlace.spec.js.
spec({ server: false, timeout: 60 })

const PAGE = files.read("test/client/pages/WebrootInPlace.html")

// a list whose rows have only a button that posts; the browser gives the click to the element that was pressed, whichever record it is of by then
const PRESSED = PAGE.replace("window.asked=[];", "window.asked=[];window.posted=[];window.rows=[['R1','One'],['R2','Two'],['R3','Three']];")
    .replace("'<m-dynamic-container id=\"Panel\"", `'<div class="table" id="Bare"><div class="tbody">'+rows.map(([id],at)=>'<div class="tr" tabindex="'+(at?-1:0)+'"><b>'+id+'</b><m-form id="Cut_'+at+'" name="Cut_'+at+'" action="/cut"><input type="hidden" name="rowId" value="'+id+'"><q-btn type="submit" label="Cut"></q-btn></m-form><i class="plain" role="button" tabindex="0">+</i></div>').join('')+'</div></div><m-dynamic-container id="Panel"`)
    .replace("'/hold':()=>{", "'/cut':()=>{posted.push(window.body.get('rowId'));return '/apps/Order?orderId=O1';},'/hold':()=>{")
feature("a page is not drawn in place while a button in it is pressed, by pointer or key, so the click goes to the record that was pressed; one that was held for longer than the page waits does nothing", {
    when() {
        const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        page.setContent(PRESSED)
        page.waitFor(() => text("PanelText") === "Open" && idle())
        return page.evaluate(async () => {
            const wait = (ms) => new Promise((done) => setTimeout(done, ms))
            const shown = () => Array.from(document.querySelectorAll("#Bare .tr b"), (el) => el.textContent).join()
            const button = (at) => document.querySelectorAll("#Bare .tr button")[at]
            const point = (el, name) => el.dispatchEvent(new PointerEvent(name, { bubbles: true, cancelable: true, pointerType: "mouse" }))
            const click = (el) => el.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true, detail: 1 }))
            const key = (el, name) => el.dispatchEvent(new KeyboardEvent(name, { bubbles: true, cancelable: true, key: " ", code: "Space", keyCode: 32 }))
            const out = {}
            const step = async (name, end, begin = (el) => point(el, "pointerdown"), gone = 0) => {
                rows.splice(0, rows.length, ["R1", "One"], ["R2", "Two"], ["R3", "Three"], ["R4", "Four"])
                moqui.inPlace.reload(vm.activeContainers.Panel)
                for (let left = 100; left && !(idle() && shown() === "R1,R2,R3,R4"); left--) await wait(10)
                await wait(30)
                posted.length = 0
                const el = button(1)
                begin(el)
                rows.splice(gone, 1)
                const left = rows.map(([id]) => id).join()
                moqui.inPlace.reload(vm.activeContainers.Panel)
                await wait(200)
                const during = shown()
                await end(el)
                await wait(60)
                const after = posted.join()
                for (let at = 100; at && shown() !== left; at--) await wait(10)
                out[name] = [during, after, shown()].join(" ")
            }
            await step("pressed", async (el) => { point(el, "pointerup"); await wait(5); click(el) })
            await step("scrolled", async (el) => { point(el, "pointercancel") })
            await step("noClick", async (el) => { point(el, "pointerup") })
            // the focus goes with a row that moves, and stays on the button where the row that was pressed is gone
            const byKey = [(el) => key(el, "keyup"), (el) => { el.focus(); key(el, "keydown") }, 1]
            await step("key", ...byKey)
            await step("left", async (el) => { point(el, "pointerup"); await wait(5); click(el) }, (el) => { point(el, "pointerdown"); window.dispatchEvent(new Event("blur")) })
            moqui.inPlace.PRESS = 60
            await step("held", async (el) => { point(el, "pointerup"); await wait(5); click(el) })
            await step("heldKey", ...byKey)
            point(button(1), "pointerdown"); point(button(1), "pointerup"); click(button(1))
            await wait(60)
            out.next = posted.join()
            return out
        })
    },
    then(out) {
        out.pressed == "R1,R2,R3,R4 R2 R2,R3,R4"
        out.scrolled == "R1,R2,R3,R4  R2,R3,R4"
        out.noClick == "R1,R2,R3,R4  R2,R3,R4"
        out.key == "R1,R2,R3,R4 R2 R1,R3,R4"
        out.left == "R2,R3,R4  R2,R3,R4"
        out.held == "R2,R3,R4  R2,R3,R4"
        out.heldKey == "R1,R3,R4  R1,R3,R4"
        out.next == "R3"
    }
})

feature("after a page was drawn that nobody asked for, a press does nothing where another record is than before, for a moment; none is drawn while the mouse goes over a row, or a row is dragged; Enter held on a button acts once", {
    when() {
        const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        page.setContent(PRESSED)
        page.waitFor(() => text("PanelText") === "Open" && idle())
        return page.evaluate(async () => {
            const { inPlace } = moqui
            const wait = (ms) => new Promise((done) => setTimeout(done, ms))
            const shown = () => Array.from(document.querySelectorAll("#Bare .tr b"), (el) => el.textContent).join()
            const button = (at) => document.querySelectorAll("#Bare .tr button")[at]
            const at = (el) => { const { left, top, width, height } = el.getBoundingClientRect(); return { clientX: left + width / 2, clientY: top + height / 2 } }
            const point = (el, name, more) => el.dispatchEvent(new PointerEvent(name, Object.assign({ bubbles: true, cancelable: true, pointerType: "mouse" }, at(el), more)))
            const press = async (el) => { point(el, "pointerdown"); point(el, "pointerup"); el.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true, detail: 1 })); await wait(30); return posted.splice(0).join() }
            const drawn = async (asked, change) => {
                change()
                const all = rows.map(([id]) => id).join()
                if (!asked) inPlace.aimed()
                inPlace.reload(vm.activeContainers.Panel)
                for (let left = 100; left && !(idle() && shown() === all); left--) await wait(5)
            }
            const out = {}
            rows.push(["R4", "Four"])
            await drawn(true, () => {})
            inPlace.AIMED = 400
            await drawn(false, () => { rows.shift() })
            out.moved = await press(button(0))
            // the same record is where it was, and the moment is over
            await wait(420)
            out.later = await press(button(0))
            await drawn(false, () => { rows[2] = ["R9", "Nine"] })
            out.stayed = await press(button(0))
            out.other = await press(button(2))
            await wait(420)
            // the user asked for it
            await drawn(true, () => { rows.shift() })
            out.asked = await press(button(0))
            await wait(400)
            // what lies over a row is pressed and not the row: a dialog and a menu that were there, one opened since; a row in it is one all the same
            const over = (id, css, body) => {
                const { left, top, width, height } = document.querySelectorAll("#Bare .tr")[0].getBoundingClientRect()
                const el = document.createElement("div")
                el.id = id
                el.innerHTML = '<div style="position:fixed;z-index:9000;left:' + left + "px;top:" + top + "px;width:" + width + "px;height:" + height * 2 + 'px">' + body + "</div>"
                document.body.appendChild(el)
                el.querySelector(css).addEventListener("click", () => { posted.push(id) })
                return el
            }
            const plain = over("q-portal--dialog--91", "button", "<button>Add</button>")
            const listed = over("q-portal--dialog--92", "button", '<div class="tbody"><div class="tr"><button>Take</button></div></div>')
            await drawn(false, () => { rows.unshift(["R0", "New"]) })
            out.over = [await press(plain.querySelector("button")), await press(button(0))].join()
            const since = over("q-portal--menu--93", ".q-item", '<div class="q-item">Open</div>')
            out.since = await press(since.querySelector(".q-item"))
            const row = listed.querySelector(".tr")
            out.within = [await press(row.querySelector("button"))]
            row.before(Object.assign(row.cloneNode(true), { textContent: "Another" }))
            out.within.push(await press(row.querySelector("button")))
            ;[plain, listed, since].forEach((el) => el.remove())
            await wait(400)
            // the mouse, and not a page that moves under it
            const move = (el, x, more) => point(el, "pointermove", Object.assign({ screenX: x, screenY: 1 }, more))
            const busy = [inPlace.isBusy()]
            move(button(0), 1); busy.push(inPlace.isBusy())
            inPlace.over.at -= 1100; busy.push(inPlace.isBusy())
            move(button(0), 1); busy.push(inPlace.isBusy())
            move(button(0), 2, { pointerType: "touch" }); busy.push(inPlace.isBusy())
            move(button(0), 3); busy.push(inPlace.isBusy())
            move(document.body, 4); busy.push(inPlace.isBusy())
            // over the rows all the time, it does not wait for ever
            move(button(0), 5); inPlace.over.since -= 16000; move(button(0), 6); busy.push(inPlace.isBusy())
            move(document.body, 7)
            out.busy = busy.map(Number).join("")
            // dragged by the browser, which gives the pointer up; the end of it may be missed
            const drag = (name) => button(0).dispatchEvent(new Event(name, { bubbles: true }))
            const dragged = []
            for (const end of [() => drag("dragend"), () => move(document.body, 8), () => { point(button(0), "pointerdown"); point(button(0), "pointercancel") }]) {
                point(button(0), "pointerdown"); drag("dragstart"); point(button(0), "pointercancel")
                inPlace.press.at -= 30000
                dragged.push(inPlace.isBusy())
                end()
                dragged.push(inPlace.isBusy())
            }
            out.dragged = dragged.map(Number).join("")
            // the browser gives a button that is none of Quasar's a click for each time that Enter repeats
            const key = (el, name, more) => el.dispatchEvent(new KeyboardEvent(name, Object.assign({ bubbles: true, cancelable: true, key: "Enter", code: "Enter", keyCode: 13 }, more)))
            const click = (el) => { const event = new MouseEvent("click", { bubbles: true, cancelable: true, detail: 0 }); event.qKeyEvent = true; el.dispatchEvent(event) }
            const el = document.querySelector("#Bare .plain")
            let clicks = 0
            el.addEventListener("click", () => { clicks++ })
            const enter = () => {
                el.focus()
                key(el, "keydown"); click(el)
                for (let left = 2; left; left--) { key(el, "keydown", { repeat: true }); click(el) }
                key(el, "keyup")
                return clicks
            }
            out.held = [enter(), enter()].join()
            await wait(20)
            // and one of Quasar's makes one more as the key comes up
            const cut = button(0)
            cut.focus()
            posted.length = 0
            key(cut, "keydown"); key(cut, "keydown", { repeat: true }); click(cut)
            await wait(60)
            // the focus was off it for the save
            cut.focus()
            key(cut, "keydown", { repeat: true })
            key(cut, "keyup")
            await wait(60)
            out.heldOn = posted.length
            key(cut, "keydown"); key(cut, "keyup")
            await wait(60)
            out.next = posted.length
            return out
        })
    },
    then(out) {
        out.moved == ""
        out.later == "R2"
        out.stayed == "R2"
        out.other == ""
        out.asked == "R3"
        out.over == "q-portal--dialog--91,"
        out.since == "q-portal--menu--93"
        out.within == ["q-portal--dialog--92", ""]
        out.busy == "01000100"
        out.dragged == "101010"
        out.held == "1,2"
        out.heldOn == 1
        out.next == 2
    }
})
