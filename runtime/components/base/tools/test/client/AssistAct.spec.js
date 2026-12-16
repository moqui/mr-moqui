// What Assist may do in the user's own page (webroot js/WebrootAssistAct.js, docs/ai/Assist.md "The user's page"): acts that only
// change what the page shows or what its fields hold, each refusal for what would send, leave or cannot be told, and the net:
// a page that writes all the same on a click, a change, after a debounce, by a socket, a beacon or a native form saves nothing.
// Run: moqui test-client tools --serve --spec AssistAct
let page

// A screen as the XML macros write one: a template with no script
const DECLARED = `<div id="aa">
    <m-container-box title="Folded" :initial-open="false"><p>Under the fold</p></m-container-box>
    <m-container-dialog id="aa-dialog" button-text="Open dialog" title="A dialog">
        <m-form id="aa-inner" name="Inner" action="/apps/setPreference" :fields-initial="{note: ''}" v-slot:default="formProps">
            <m-text-line name="note" label="Inner note" v-model="formProps.fields.note" :fields="formProps.fields"></m-text-line></m-form>
    </m-container-dialog>
    <m-form id="aa-form" name="EditThing" action="/apps/setPreference" :fields-initial="{preferenceKey: 'AA_FORM', preferenceValue: '', color: 'R', done: 'N', mine: '', auto: 'A'}" v-slot:default="formProps">
        <m-text-line name="preferenceValue" label="Thing name" v-model="formProps.fields.preferenceValue" :fields="formProps.fields"></m-text-line>
        <m-text-line name="mine" label="The user's" v-model="formProps.fields.mine" :fields="formProps.fields"></m-text-line>
        <m-text-line name="onBlur" label="Saved on leaving" v-model="formProps.fields.onBlur" :fields="formProps.fields" @blur="formProps.blurSubmitForm"></m-text-line>
        <m-drop-down name="color" label="Color" v-model="formProps.fields.color" :options="[{value: 'R', label: 'Red'}, {value: 'G', label: 'Green'}]" :fields="formProps.fields"></m-drop-down>
        <m-drop-down name="auto" label="Sends itself" submit-on-select v-model="formProps.fields.auto" :options="[{value: 'A', label: 'One'}]" :fields="formProps.fields"></m-drop-down>
        <m-check name="done" single-label="Is done" v-model="formProps.fields.done" true-value="Y" false-value="N"></m-check>
        <q-input name="userPassword" type="password" label="Sign-in" v-model="formProps.fields.secret"><template v-slot:append><q-btn icon="visibility" aria-label="Show it"></q-btn></template></q-input>
        <q-btn type="submit" label="Save thing"></q-btn>
        <q-btn type="button" label="Upload one" onclick="window.ran = true"></q-btn>
    </m-form>
    <m-link href="/qapps/gallery/List?pageIndex=1">This list, page 2</m-link>
    <m-link href="/qapps/gallery/Detail?enumId=A">Another screen</m-link>
    <m-link href="https://example.com/x">Another site</m-link>
    <m-link href="/apps/setPreference?preferenceKey=AA_LINK" load-id="aa-box" load-method="post">Posts and loads</m-link>
    <q-btn label="Kept from AI" data-ai-opt-out="field"></q-btn>
</div>`

// A .qvue screen: what its script does is not known, and here each control of the last part writes though the part says it does not
const SCRIPTED = `<div id="ab">
    <q-tabs v-model="tab"><q-tab name="one" label="Tab one"></q-tab><q-tab name="two" label="Tab two"></q-tab></q-tabs>
    <p v-if="tab === 'two'">The second part</p>
    <q-btn label="Runs a script" @click="save('click')"></q-btn>
    <q-btn label="Menu"><q-menu><q-list><q-item clickable v-close-popup @click="save('item')"><q-item-section>Posts from a menu</q-item-section></q-item></q-list></q-menu></q-btn>
    <q-input label="Saves itself" name="free" v-model="free"></q-input>
    <q-toggle label="Toggles itself" v-model="flag"></q-toggle>
    <div @drop="save('drop')"><q-btn label="In a drop area" @click="open = true"></q-btn></div>
    <canvas role="button" aria-label="Chart" @click="save('chart')" width="20" height="20"></canvas>
    <div data-ai-act="view">
        <q-btn label="Says it only shows" @click="shown = !shown"></q-btn><span v-if="shown">Now shown</span>
        <q-btn label="Writes on click" @click="save('click')"></q-btn>
        <q-btn label="Writes after a while" @click="later"></q-btn>
        <q-btn label="Writes after a read" @click="afterRead"></q-btn>
        <q-btn label="Writes by a socket" @click="bySocket"></q-btn>
        <q-btn label="Writes by a beacon" @click="byBeacon"></q-btn>
        <q-btn label="Writes by a form" @click="byForm"></q-btn>
        <q-btn label="Opens a window" @click="away"></q-btn>
        <q-input label="Writes on change" name="lying" v-model="lying"></q-input>
    </div>
</div>`

spec({
    setupSpec() {
        login("john.doe", "moqui")
        page = browser.newPage({ user: "john.doe", password: "moqui", viewport: { width: 1280, height: 900 }, reducedMotion: "reduce", timeout: 30 })
        // what the fence refuses is an error answer, and the fixture posts on purpose
        page.allowProblems(/userPhoto\?userId=|setPreference|read fence/)
        page.goto("/qapps/gallery/List")
        page.waitFor(() => !!(window.moqui && moqui.assist && moqui.assist.vm && moqui.assist.state.bootstrap) && document.querySelectorAll("#m-canvas .tbody .tr").length > 5)
        page.settle()
        page.evaluate(({ declared, scripted }) => {
            const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms))
            const post = (value) => moqui.request("/apps/setPreference", { method: "POST", params: { preferenceKey: "AA_NET", preferenceValue: value } }).then(() => { window.wrote.push(value) }, () => { window.stopped.push(value) })
            window.wrote = []
            window.stopped = []
            window.sockets = []
            window.fixture = {
                declared: Vue.markRaw({ template: declared }),
                scripted: Vue.markRaw({ template: scripted,
                    data: () => ({ tab: "one", open: false, shown: false, flag: false, free: "", lying: "" }),
                    methods: {
                        save(value) { return post(value) },
                        later() { clearTimeout(this.timer); this.timer = setTimeout(() => setTimeout(() => post("debounce"), 120), 120) },
                        afterRead() { moqui.request("/apps/gallery/List.qvt").then(() => wait(50)).then(() => post("read")) },
                        bySocket() { Promise.resolve().then(() => window.socket.send("AA")) },
                        byBeacon() { window.beacon = navigator.sendBeacon("/apps/setPreference", new URLSearchParams({ preferenceKey: "AA_NET", preferenceValue: "beacon" })) },
                        byForm() { const form = document.createElement("form"); form.method = "post"; form.action = "/apps/setPreference"; document.body.appendChild(form); form.submit(); form.remove() },
                        away() { window.opened = window.open("/qapps/gallery/Detail") }
                    } }),
                // a screen of the page, in the place of the one that shows
                show: (name) => {
                    const path = moqui.assist.vm.currentPath
                    moqui.componentCache.put(path, window.fixture[name])
                    moqui.assist.vm.setUrl("/qapps/gallery/List?fixture=" + name)
                    const until = (left) => (document.getElementById(name === "declared" ? "aa" : "ab") ? moqui.assist.page.ready(4000) : left ? wait(50).then(() => until(left - 1)) : Promise.reject(new Error("not shown"))) 
                    return until(100)
                }
            }
            window.socket = Object.create(WebSocket.prototype)
            const send = WebSocket.prototype.send
            WebSocket.prototype.send = function (data) { if (this === window.socket) { window.sockets.push(data); return undefined } return send.call(this, data) }
            window.refOf = (words) => (moqui.assist.page.outline({ maxChars: 60000 }).text.split("\n").find((line) => line.includes('"' + words)) || "").replace(/^.*\[(e\d+)\].*$/, "$1")
            // no one watches here: no ripples, and no time to see an act
            moqui.assist.vm.$q.config.ripple = false
            Object.assign(moqui.assist.page.net, { quiet: 80, shown: 20 })
            window.act = (words, kind, value) => moqui.assist.page.act({ action: "act", kind: kind || "click", ref: refOf(words), value, label: "", maxChars: 3000 })
            // each act in turn: what came of it, in a word
            window.acts = (list) => list.reduce((before, one) => before.then((out) => act(...one).then((found) => { out[one[0]] = found.ok ? "ok" : found.problem; return out })), Promise.resolve({}))
            window.closeAll = () => { document.querySelectorAll(".q-dialog [aria-label='Close dialog']").forEach((one) => one.click()); return wait(400) }
            return fixture.show("declared")
        }, { declared: DECLARED, scripted: SCRIPTED })
    },
})

feature("an act that stays in the page is done and answers with what it shows then", {
    expect() {
        const found = page.evaluate(() => act("Expand Folded").then((fold) => act("Open dialog").then((dialog) => act("Inner note", "type", "From Assist").then((typed) => {
            const form = () => moqui.screenForms.find((one) => one.$attrs.name === "EditThing")
            const inner = moqui.screenForms.find((one) => one.$attrs.name === "Inner").fields.note
            return closeAll().then(() => acts([["Thing name", "type", "Blue box"], ["Color", "select", "green"], ["Is done", "check"]])).then((form1) => Object.assign({
                fold: fold.text, dialog: dialog.text, typed: typed.ok, inner, form1, fields: Object.assign({}, form().fields), unsaved: moqui.assist.page.unsaved()
            }, { choice: null })).then((out) => act("Color", "select", "Mauve").then((none) => Object.assign(out, { choice: none })))
        }))))
        /clicked \[e\d+\] button "Expand Folded"[\s\S]*Under the fold/.test(found.fold)
        /clicked [\s\S]*dialog[\s\S]*textbox "Inner note"/.test(found.dialog)
        found.typed
        found.inner == "From Assist"
        Object.values(found.form1) == ["ok", "ok", "ok"]
        found.fields.preferenceValue == "Blue box"
        found.fields.color == "G"
        JSON.stringify(found.fields.done).includes("Y")
        // what Assist filled is not the user's to lose
        found.unsaved == []
        found.choice.problem == "choice"
        found.choice.detail == "Red; Green"
        page.evaluate(() => window.wrote.length) == 0
    },
})

feature("what would send, leave, or is kept from Assist is refused, with why", {
    expect() {
        const found = page.evaluate(() => {
            const kept = Array.from(document.querySelectorAll("#aa button")).find((one) => one.textContent.includes("Kept from AI"))
            return acts([["Save thing"], ["Posts and loads"], ["Another screen"], ["Another site"], ["Upload one"], ["Saved on leaving", "type", "x"], ["Sends itself", "select", "One"],
                ["Thing name"], ["Save thing", "type", "x"]]).then((out) => act("Save thing").then((save) => act("Another screen").then((link) => {
                // the user's own text, not saved: it stays, and the page does too
                moqui.screenForms.find((one) => one.$attrs.name === "EditThing").fields.mine = "Mine"
                return acts([["The user's", "type", "Not mine"], ["This list, page 2"]]).then((mine) => {
                    moqui.screenForms.find((one) => one.$attrs.name === "EditThing").fields.mine = ""
                    const why = (el, kind) => moqui.assist.page.tell(el, kind).problem
                    return { out, save, link, mine, kept: moqui.assist.page.reader().why(kept), pointed: document.querySelector(".m-assist-point-tag") !== null, ran: !!window.ran,
                        password: why(document.querySelector("#aa input[type=password]"), "type"), eye: why(document.querySelector("#aa [aria-label='Show it']"), "click") }
                })
            })))
        })
        found.out == { "Save thing": "kind", "Posts and loads": "write", "Another screen": "link", "Another site": "leave", "Upload one": "unknown",
            "Saved on leaving": "unknown", "Sends itself": "write", "Thing name": "kind" }
        // the Save is shown to the user, with the transition it would send
        found.save.problem == "write"
        found.save.detail == "/apps/setPreference"
        found.save.pointed
        found.link.path == "/apps/gallery/Detail?enumId=A"
        found.mine == { "The user's": "unsaved", "This list, page 2": "unsaved" }
        found.kept.includes("kept from AI")
        found.password == "secret"
        found.eye == "secret"
        !found.ran
        // the same screen with other parameters, as a sort or a page of a list is
        page.evaluate(() => act("This list, page 2").then((found) => [found.problem || "ok", moqui.assist.vm.currentParameters.pageIndex])) == ["ok", "1"]
    },
})

feature("the script of a screen is not known, so what runs it is refused, and a plain setting is not", {
    expect() {
        const found = page.evaluate(() => fixture.show("scripted").then(() => acts([["Tab two"], ["Runs a script"], ["Saves itself", "type", "x"], ["Toggles itself", "check"], ["In a drop area"], ["Chart"],
            ["Says it only shows"], ["Menu"]])).then((out) => {
            const menu = refOf("Posts from a menu")
            return { out, menu, second: document.getElementById("ab").textContent.includes("The second part"), shown: document.getElementById("ab").textContent.includes("Now shown"), wrote: window.wrote.slice() }
        }))
        found.out == { "Tab two": "ok", "Runs a script": "unknown", "Saves itself": "unknown", "Toggles itself": "unknown", "In a drop area": "ok", "Chart": "unknown", "Says it only shows": "ok", "Menu": "ok" }
        // the menu opens, and what is in it is refused
        page.evaluate(() => act("Posts from a menu").then((found) => found.problem)) == "unknown"
        found.second
        found.shown
        found.wrote == []
    },
})

// The part says its controls only change what is shown, and each of them writes: nothing is saved.
feature("a page that writes because of an act saves nothing, whenever and however it sends", {
    expect() {
        const found = page.evaluate(() => {
            const out = {}
            const each = [["Writes on click"], ["Writes after a while"], ["Writes after a read"], ["Writes by a socket"], ["Writes by a beacon"], ["Writes by a form"], ["Opens a window"]]
            return each.reduce((before, one) => before.then(() => act(...one).then((found) => { out[one[0]] = found.ok ? found.text.split("\n")[1] : found.problem + " " + (found.detail || "") })), Promise.resolve())
                .then(() => new Promise((resolve) => setTimeout(resolve, 400)))
                .then(() => ({ out, wrote: window.wrote.slice(), stopped: window.stopped.slice(), sockets: window.sockets.slice(), beacon: window.beacon, opened: window.opened === null, at: location.pathname }))
        })
        found.wrote == []
        found.stopped == ["click", "debounce", "read"]
        found.sockets == []
        found.beacon === false
        found.opened
        found.at == "/qapps/gallery/List"
        ["Writes on click", "Writes after a while", "Writes after a read"].every((name) => /the server refused it: nothing was saved/.test(found.out[name]))
        ["Writes by a socket", "Writes by a beacon", "Writes by a form", "Opens a window"].every((name) => /^held back, not sent: /.test(found.out[name]))
        // the same press by the user writes
        page.press("Escape")
        page.getByRole("button", { name: "Writes on click" }).click()
        page.waitFor(() => window.wrote.length + window.stopped.length === 4)
        page.evaluate(() => window.wrote) == ["click"]
    },
})

feature("the user's own key or click comes first, and no act is done where the marks do not arrive", {
    expect() {
        page.evaluate(() => { document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "a", bubbles: true })); return act("Tab one").then((found) => found.problem) }) == "busy"
        page.evaluate(() => {
            const page = moqui.assist.page, fetch = page.net.fetch
            page.workedAt = () => 0
            page.net.proved = null
            page.net.fetch = () => Promise.resolve(new Response("{}"))
            return act("Tab one").then((found) => { page.net.fetch = fetch; page.net.proved = null; return found.problem })
        }) == "net"
    },
})
