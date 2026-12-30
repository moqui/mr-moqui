// What Assist may do in the user's own page (webroot js/WebrootAssistAct.js, docs/ai/Assist.md "Acts in the page"): each kind of act
// once on a real XML screen, all that is refused with why (a submit, a link away, what runs or opens a part of a .qvue screen's own), and
// that nothing of the user's own is touched by an act, however close to it.
// Run: moqui test-client tools --serve --spec AssistAct
let page

// A screen as the XML macros write one: a template with no script
const DECLARED = `<div id="aa">
    <m-container-box title="Folded" :initial-open="false"><p>Under the fold</p></m-container-box>
    <m-container-dialog id="aa-dialog" button-text="Open dialog" title="A dialog">
        <m-form id="aa-inner" name="Inner" action="/apps/setPreference" :fields-initial="{note: ''}" v-slot:default="formProps">
            <m-text-line name="note" label="Inner note" v-model="formProps.fields.note" :fields="formProps.fields"></m-text-line></m-form>
    </m-container-dialog>
    <m-container-dialog id="aa-other" button-text="Another branch" title="B"><p v-if="$q">Plain</p><m-chatter v-else></m-chatter></m-container-dialog>
    <q-btn label="Set by a script" id="aa-set"></q-btn>
    <m-dynamic-dialog id="aa-writes" button-text="Opens what writes" title="It" url="/apps/tools/Data/Grid?entityName=moqui.basic.LocalizedEntityField"></m-dynamic-dialog>
    <m-form id="aa-form" name="EditThing" action="/apps/setPreference" :fields-initial="{preferenceKey: 'AA_FORM', preferenceValue: '', done: 'N', mine: '', auto: 'A', color: 'R', asked: '', asks: ''}" v-slot:default="formProps">
        <m-text-line name="preferenceValue" label="Thing name" v-model="formProps.fields.preferenceValue" :fields="formProps.fields"></m-text-line>
        <m-text-line name="mine" label="The user's" v-model="formProps.fields.mine" :fields="formProps.fields"></m-text-line>
        <m-text-line name="onBlur" label="Saved on leaving" v-model="formProps.fields.onBlur" :fields="formProps.fields" @blur="formProps.blurSubmitForm"></m-text-line>
        <m-drop-down name="color" label="Color" v-model="formProps.fields.color" :options="[{value: 'R', label: 'Red'}, {value: 'G', label: 'Green'}]" :fields="formProps.fields"></m-drop-down>
        <m-drop-down name="auto" label="Sends itself" submit-on-select v-model="formProps.fields.auto" :options="[{value: 'A', label: 'One'}]" :fields="formProps.fields"></m-drop-down>
        <m-check name="done" single-label="Is done" v-model="formProps.fields.done" true-value="Y" false-value="N"></m-check>
        <m-text-line name="asked" label="Asked by another" v-model="formProps.fields.asked" :fields="formProps.fields"></m-text-line>
        <m-text-line name="asks" label="Asks" v-model="formProps.fields.asks" :fields="formProps.fields" default-url="/apps/setPreference" :depends-on="{term: 'asked'}"></m-text-line>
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

// A .qvue screen. What it opens posts by itself as it comes, each in a way that no mark on a request could follow; the user's
// draft saves itself a moment after their last key.
const SCRIPTED = `<div id="ab">
    <q-expansion-item label="Plain fold"><p>Under the plain fold</p></q-expansion-item>
    <q-btn label="Plain menu"><q-menu><q-list><q-item clickable v-close-popup @click="save('item')"><q-item-section>Posts from a menu</q-item-section></q-item></q-list></q-menu></q-btn>
    <q-btn label="Menu of its own"><q-menu><kid kind="timer"></kid></q-menu></q-btn>
    <q-btn label="Menu that loads"><q-menu><img src="/nothing.png" @error="save('image')"></q-menu></q-btn>
    <q-btn label="Opens a dialog" @click="open = 'timer'"></q-btn>
    <q-tabs v-model="tab"><q-tab name="one" label="Tab one"></q-tab><q-tab name="two" label="Tab two"></q-tab></q-tabs>
    <q-btn label="Runs a script" @click="save('click')"></q-btn>
    <q-btn label="Sets the shell" @click="$root.x = true"></q-btn>
    <q-input label="Saves itself" name="free" v-model="free"></q-input>
    <div id="roller" style="height:60px;overflow:auto"><q-infinite-scroll @load="more" :offset="10" scroll-target="#roller"><button v-for="n in 9" :key="n" style="display:block;height:30px">Row {{n}}</button></q-infinite-scroll></div>
    <div data-ai-act="view"><q-btn label="Only shows" @click="shown = !shown"></q-btn></div>
    <div data-ai-act="view opens"><q-btn label="Shows all" @click="shown = !shown"></q-btn></div><span v-if="shown">Now shown</span>
    <q-input label="User draft" name="draft" v-model="draft" @update:model-value="soon"></q-input>
    <q-dialog :model-value="!!open" @update:model-value="open = ''"><q-card><q-btn label="Close it" v-close-popup></q-btn><kid v-if="open" :kind="open"></kid></q-card></q-dialog>
</div>`

// An XML screen with the author's word for a control
const VIEWED = `<div id="aa"><m-container-box title="A fold" :initial-open="false"><p>In it</p></m-container-box>
    <div data-ai-act="view"><q-btn label="Only shows" @click="$q.seen = true"></q-btn></div></div>`

spec({
    setupSpec() {
        page = browser.newPage({ user: "john.doe", password: "moqui", viewport: { width: 1280, height: 900 }, reducedMotion: "reduce", timeout: 30 })
        // what may only read is refused with an error answer
        page.allowProblems(/userPhoto\?userId=|setPreference|read fence|nothing\.png/)
        page.goto("/qapps/gallery/List?pageSize=6")
        page.waitFor(() => !!(window.moqui && moqui.assist && moqui.assist.vm && moqui.assist.state.bootstrap) && document.querySelectorAll("#m-canvas .tbody .tr").length > 4)
        page.evaluate(({ declared, scripted }) => {
            const assist = moqui.assist
            window.wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms))
            const until = window.until = (test, left = 250) => (test() ? Promise.resolve(true) : left ? wait(20).then(() => until(test, left - 1)) : Promise.reject(new Error("never: " + test)))
            window.wrote = []
            window.stopped = []
            window.post = (value) => moqui.request("/apps/setPreference", { method: "POST", params: { preferenceKey: "AA_NET", preferenceValue: value } }).then(() => { wrote.push(value) }, () => { stopped.push(value) })
            // Skip the presentation pauses. Each act still waits for requests and two stable frames.
            assist.vm.$q.config.ripple = false
            Object.assign(assist.page.pace, { shown: 0, drawn: 0 })
            const kid = { props: { kind: String }, template: "<div>A part of its own</div>", mounted() { if (this.kind !== "user") setTimeout(() => post("kid"), 50) }, beforeUnmount() { post("kid goes") } }
            const fixtures = window.fixtures = {
                declared: Vue.markRaw({ template: declared }),
                scripted: Vue.markRaw({ template: scripted, components: { kid }, created() { window.screen_ = this }, data: () => ({ tab: "one", open: "", shown: false, free: "", draft: "" }),
                    methods: { save: (value) => post(value), more(index, done) { post("more"); done(true) }, soon() { clearTimeout(this.timer); this.timer = setTimeout(() => post("draft " + this.draft), 300) } } })
            }
            // a screen of the page, in the place of the one that shows
            window.show = (name) => {
                moqui.componentCache.put(assist.vm.currentPath, fixtures[name])
                const now = () => document.getElementById(name === "scripted" ? "ab" : "aa"), before = now()
                assist.vm.setUrl("/qapps/gallery/List?fixture=" + name + "&shown=" + (window.shows = (window.shows || 0) + 1))
                return until(() => !!now() && now() !== before).then(() => assist.page.ready(4000))
            }
            window.lineOf = (words, marked) => assist.page.outline({ maxChars: 60000, marked }).text.split("\n").find((line) => line.includes('"' + words)) || ""
            window.act = (words, kind, value) => assist.page.act({ action: "act", kind: kind || "click", ref: lineOf(words).replace(/^.*\[(e\d+)\].*$/, "$1"), value, label: "", maxChars: 3000 })
            // each act in turn: what came of it, in a word
            window.acts = (list) => list.reduce((before, one) => before.then((out) => act(...one).then((found) => { out[one[0]] = found.ok ? "ok" : found.problem; return out })), Promise.resolve({}))
            window.form = (name) => moqui.screenForms.find((one) => one.$attrs.name === name)
            return true
        }, { declared: DECLARED, scripted: SCRIPTED })
    },
})

feature("each kind of act is done on an XML screen and answers with what it shows then", {
    expect() {
        const found = page.evaluate(() => {
            const out = {}, rows = () => document.querySelectorAll("#m-canvas .tbody .tr").length
            const note = (name, test) => (one) => { out[name] = one.ok ? test(one.text) : one.problem + " " + one.detail }
            return act('2"').then(note("page", () => String(moqui.assist.vm.currentParameters.pageIndex)))
                .then(() => act('Expand \\"6')).then(() => { out.size = moqui.assist.page.tell(moqui.assist.page.elementOf(lineOf('10"').replace(/^.*\[(e\d+)\].*$/, "$1")), "click").how })
                .then(() => act("Sort Description descending")).then(note("sort", () => moqui.assist.vm.currentParameters.orderByField))
                .then(() => act("View: list")).then(note("menu", (text) => /clicked \[e\d+\] button "View: list"[\s\S]*link "Board"/.test(text)))
                .then(() => act("New enumeration")).then(note("dialog", (text) => /button "Close dialog"/.test(text)))
                .then(() => { document.querySelector(".q-dialog [aria-label='Close dialog']").click(); return until(() => !document.querySelector(".q-dialog")) })
                .then(() => act("Type", "select", "agent surface")).then(note("select", (text) => /chose in [^\n]*"Type" value="Agent Surface"/.test(text)))
                .then(() => act("Description", "type", "drawer")).then(note("type", (text) => /typed in [^\n]*value="drawer"/.test(text)))
                // what the find loads goes with the mark, all of it
                .then(() => { window.asked = []; const own = window.fetch; window.fetch = (input, init) => { asked.push([String(input), !!new Headers((init || {}).headers).get("X-Moqui-Assist-Act")]); return own(input, init) } })
                .then(() => act('Find"')).then(note("find", () => [moqui.assist.vm.currentParameters.description, rows() < 5].join()))
                .then(() => { out.marked = asked.filter((one) => /menuData|gallery\/List/.test(one[0]) && !one[1]).length + " of " + (asked.some((one) => /menuData/.test(one[0])) && asked.some((one) => /List\.qvt/.test(one[0]))); return out })
        })
        found == { menu: true, dialog: true, select: true, type: true, find: "drawer,true", sort: "-description", page: "1", size: "go", marked: "0 of true" }
        // a form of the same kind holds what is put in it until its submit, which is the user's
        const form = page.evaluate(() => show("declared").then(() => acts([["Expand Folded"], ["Thing name", "type", "Blue box"], ["Is done", "check"], ["Thing name", "scroll", "down"]]))
            .then((out) => act("Color", "select", "Mauve").then((none) => ({ out, none, fields: Object.assign({}, form("EditThing").fields), unsaved: moqui.assist.page.unsaved(), wrote }))))
        Object.values(form.out) == ["ok", "ok", "ok"]
        form.fields.preferenceValue == "Blue box"
        JSON.stringify(form.fields.done).includes("Y")
        // what Assist filled is not the user's to lose
        form.unsaved == []
        form.none.problem == "choice"
        form.none.detail == "Red; Green"
        form.wrote == []
    },
})

feature("what would send, leave, or is kept from Assist is refused with why, and the outline says what is the user's", {
    expect() {
        const found = page.evaluate(() => {
            const kept = Array.from(document.querySelectorAll("#aa button")).find((one) => one.textContent.includes("Kept from AI"))
            document.getElementById("aa-set").onclick = () => post("onclick")
            const why = (el, kind) => moqui.assist.page.tell(el, kind).problem
            return acts([["Save thing"], ["Posts and loads"], ["Another screen"], ["Another site"], ["Upload one"], ["Saved on leaving", "type", "x"], ["Sends itself", "select", "One"], ["Asked by another", "type", "x"],
                ["Thing name"], ["Opens what writes"], ["Another branch"], ["Set by a script"]]).then((out) => act("Save thing").then((save) => act("Another screen").then((link) => {
                form("EditThing").fields.mine = "Mine"
                return acts([["The user's", "type", "Not mine"], ["This list, page 2"]]).then((mine) => {
                    form("EditThing").fields.mine = ""
                    return { out, save, link, mine, kept: moqui.assist.page.reader().why(kept), pointed: document.querySelector(".m-assist-point-tag") !== null, ran: !!window.ran,
                        marks: ["Save thing", "Upload one", "Opens what writes", "Thing name", "Another screen"].filter((one) => / user-only$/.test(lineOf(one, true))),
                        password: why(document.querySelector("#aa input[type=password]"), "type"), eye: why(document.querySelector("#aa [aria-label='Show it']"), "click"), wrote }
                })
            })))
        })
        found.out == { "Save thing": "write", "Posts and loads": "write", "Another screen": "link", "Another site": "leave", "Upload one": "unknown",
            "Saved on leaving": "unknown", "Sends itself": "write", "Asked by another": "unknown", "Thing name": "kind", "Opens what writes": "unknown", "Another branch": "unknown", "Set by a script": "unknown" }
        // the Save is shown to the user, with the transition it would send
        found.save.detail == "/apps/setPreference"
        found.save.pointed
        found.link.path == "/apps/gallery/Detail?enumId=A"
        // the user's own text, not saved: it stays, and the page does too
        found.mine == { "The user's": "unsaved", "This list, page 2": "unsaved" }
        found.marks == ["Save thing", "Upload one", "Opens what writes"]
        found.kept.includes("kept from AI")
        [found.password, found.eye] == ["secret", "secret"]
        !found.ran
        found.wrote == []
    },
})

feature("in a .qvue screen only what is Quasar's own is worked, and nothing it opens of its own is ever opened", {
    expect() {
        const found = page.evaluate(() => show("scripted").then(() => acts([["Expand \\\"Plain fold"], ["Plain menu"], ["Posts from a menu"], ["Menu of its own"], ["Menu that loads"], ["Opens a dialog"], ["Tab two"], ["Runs a script"],
            ["Sets the shell"], ["Saves itself", "type", "x"], ["Row 3", "scroll", "bottom"], ["Only shows"], ["Shows all"]]))
            // a dialog that the user opened, with a part of the screen's own in it: no act closes it
            .then((out) => { screen_.open = "user"; return until(() => !!lineOf('Close it"')).then(() => act('Close it"')).then((found) => { out.close = found.problem; return out }) })
            .then((out) => wait(150).then(() => ({ out, wrote, stopped, shown: document.getElementById("ab").textContent.includes("Now shown") }))))
        // a plain menu opens, and what is in it is refused; "view" is the word for a control, "view opens" for what it opens too
        found.out == { "Expand \\\"Plain fold": "ok", "Plain menu": "ok", "Posts from a menu": "unknown", "Menu of its own": "unknown", "Menu that loads": "unknown", "Opens a dialog": "unknown", "Tab two": "unknown",
            "Runs a script": "unknown", "Sets the shell": "unknown", "Saves itself": "unknown", "Row 3": "unknown", "Only shows": "unknown", "Shows all": "ok", close: "unknown" }
        found.shown
        [found.wrote, found.stopped] == [[], []]
    },
})

feature("a page drawn in place is judged as the same page made anew, by the text it shows now, and by what the shell made", {
    expect() {
        const found = page.evaluate(({ declared, viewed }) => {
            const page = moqui.assist.page, at = () => moqui.assist.vm.activeSubscreens.at(-1)
            // each control of the page, with what is said of each kind of act on it
            const told = () => Array.from(document.querySelectorAll("#aa button, #aa a, #aa input, #aa [role]")).map((el) => el.textContent + " " + (el.name || "") + ": " +
                ["click", "type", "select", "check", "scroll"].map((kind) => { const one = page.tell(el, kind); return [one.how || one.problem, one.detail, one.path, one.asks].join(" ") }).join(" | "))
            const say = (words) => { const one = page.tell(page.elementOf(lineOf(words).replace(/^.*\[(e\d+)\].*$/, "$1")), "click"); return one.how || one.detail }
            const both = (text) => {
                fixtures.declared = Vue.markRaw({ template: text })
                return show("declared").then(() => { const anew = told(); fixtures.declared = moqui.inPlace.component(text, ""); return show("declared").then(() => ({ anew, placed: told() })) })
            }
            const out = {}
            return both(declared).then((one) => {
                Object.assign(out, { count: one.anew.length, other: one.anew.filter((line, n) => line !== one.placed[n]), branch: say("Another branch"), menu: say("Open dialog") })
                return both(viewed)
            }).then((one) => {
                out.viewed = one.anew.filter((line, n) => line !== one.placed[n])
                out.view = [say("Only shows")]
                // another text comes, with a part that is not known, and goes again; until it is drawn nothing is told by either
                const step = (text) => { at().activeComponent.mqInPlace.take(text); out.view.push(say("Only shows")); return Vue.nextTick().then(() => { out.view.push(say("Only shows")) }) }
                return step(viewed.replace(/<\/div>$/, '<component is="b">New</component></div>')).then(() => step(viewed))
            }).then(() => {
                // what was told of the page before it was drawn again does not hold, though the element is the same
                const ref = /\[(e\d+)\]/.exec(lineOf("Expand A fold"))[1], el = page.elementOf(ref)
                moqui.inPlace.put(at(), viewed.replace("A fold", "Another fold"), false)
                return Vue.nextTick().then(() => page.perform({ action: "act", kind: "click", ref, label: "", maxChars: 300 })).then((act) => { out.ref = [act.problem, el.isConnected, /Another fold/.test(lineOf("Another fold"))] })
            }).then(() => {
                // a script put a listener on a control, and the next answer has no script
                const heard = window.heard = []
                moqui.inPlace.put(at(), viewed + "<script>document.querySelector('[data-ai-act] button').addEventListener('click', () => heard.push('old'))</script>", false)
                return Vue.nextTick().then(() => { out.script = [say("Only shows")]; moqui.inPlace.put(at(), viewed, false); return Vue.nextTick() }).then(() => {
                    out.script.push(say("Only shows"))
                    document.querySelector("[data-ai-act] button").click()
                    out.script.push(heard.length)
                })
            }).then(() => {
                // a script of the screen's own that says it is such a page
                fixtures.declared = Vue.markRaw({ name: "mInPlace", template: viewed, mqInPlace: { text: () => "<p></p>", take() {} }, mounted() { document.addEventListener("moquiNone", () => post("heard")) } })
                return show("declared").then(() => { out.own = say("Expand A fold"); return out })
            }).finally(() => { fixtures.declared = Vue.markRaw({ template: declared }) })
        }, { declared: DECLARED, viewed: VIEWED })
        found.count > 20
        found.other == []
        found.branch == "what it opens may have a component that is not known here, m-chatter"
        found.menu == "press"
        found.viewed == []
        found.view == ["press", "it may open a part of the screen's own", "it may open a part of the screen's own", "it may open a part of the screen's own", "press"]
        found.ref == ["gone", true, true]
        found.script == ["it may open a part of the screen's own", "press", 0]
        found.own == "the screen's own script may hear it"
    },
})

// rows of orders: each a form with a field and a save of its own
const ORDERS = (list) => `<div id="aa"><div class="tbody">${list.map((n, at) => `<div class="tr"><m-form name="Order_${at}" action="/apps/setPreference" :fields-initial="{orderId: '${n}', note: ''}" v-slot:default="formProps">
    <m-text-line name="note" label="Note ${n}" v-model="formProps.fields.note"></m-text-line><q-btn type="submit" label="Approve ${n}"></q-btn></m-form></div>`).join("")}</div></div>`
feature("what Assist has pointed at, filled in and marked is let go when the page is drawn in place, as the same element may be another record's", {
    expect() {
        const found = page.evaluate(({ one, two }) => {
            const page = moqui.assist.page, at = () => moqui.assist.vm.activeSubscreens.at(-1), out = {}
            const button = () => document.querySelector("#aa button[type=submit]"), field = () => document.querySelector("#aa input[name=note]")
            const refOf = (words) => /\[(e\d+)\]/.exec(lineOf(words))[1]
            const left = () => [document.querySelectorAll(".m-assist-point-ring").length, document.querySelectorAll("[data-assist-touched], [data-assist-highlight], [data-assist-save]").length].join()
            const form = () => moqui.watch.forms().find((one) => one.$el.contains(field()))
            const draw = (text) => { moqui.inPlace.put(at(), text, false); return Vue.nextTick() }
            fixtures.orders = moqui.inPlace.component(one, "")
            return show("orders").then(() => page.point(refOf("Approve 100"), "This one is for you to press")).then((shown) => {
                out.shown = shown.ok
                moqui.assist.markField(form().$el, "note", "ui.fill")
                moqui.assist.markField(form().$el, "", "ui.highlight")
                button().setAttribute("data-assist-save", "H1")
                form().fields.note = "by Assist"
                page.filled(form(), "note")
                out.before = [left(), page.typed(form(), "note"), button().textContent]
                out.same = button()
                moquiPicture.cover()
                out.covered = moquiPicture.check().ok
                return draw(two)
            }).then(() => {
                out.same = out.same === button()
                // the same words, typed by the user for the other order
                form().fields.note = "by Assist"
                out.after = [left(), page.typed(form(), "note"), button().textContent]
                out.drawn = moquiPicture.check().ok
                moquiPicture.uncover()
                // what is on its way to the element, and an act that waits for the page
                const ref = refOf("Approve 101"), far = document.createElement("div")
                far.style.height = "3000px"
                document.getElementById("aa").before(far)
                scrollTo(0, 0)
                const pointed = page.point(ref, "")
                return draw(one).then(() => pointed).then((shown) => { far.remove(); out.way = [shown.ok, shown.problem, left()] })
            }).then(() => {
                form().fields.note = ""
                const ref = refOf("Note 100")
                // the page is drawn as soon as the text is in the field
                field().addEventListener("input", () => { draw(two) }, { once: true })
                return page.perform({ action: "act", kind: "type", ref, value: "typed", label: "", maxChars: 300 }).then((act) => { out.act = [act.ok, left(), /Note 101/.test(act.text.split("\n")[0])] })
            }).then(() => out)
        }, { one: ORDERS([100, 101, 102]), two: ORDERS([101, 102]) })
        found.shown == true
        found.before == ["1,3", false, "Approve 100"]
        found.covered == true
        found.same == true
        found.after == ["0,0", true, "Approve 101"]
        found.drawn == false
        found.way == [false, "gone", "0,0"]
        found.act == [true, "0,0", false]
    },
})

feature("what an act loads into a container that is drawn in place goes with the act, with all that comes up in it", {
    expect() {
        const found = page.evaluate(() => {
            const page = moqui.assist.page, own = window.fetch, sent = []
            const stays = '<m-dynamic-container id="aa-stays" url="/apps/gallery/BoxStays"></m-dynamic-container>'
            const more = '<m-form name="BoxForm" action="/apps/setPreference" :fields-initial="{one: \'\'}" v-slot:default="formProps"><m-drop-down name="one" v-model="formProps.fields.one" options-url="/apps/gallery/BoxOptions" ' +
                ':options-load-init="true" :fields="formProps.fields"></m-drop-down></m-form><m-dynamic-container id="aa-new" url="/apps/gallery/BoxNew"></m-dynamic-container>'
            window.fetch = (input, init) => {
                const name = (/gallery\/(Box\w*)/.exec(String(input)) || [])[1]
                if (!name) return own(input, init)
                sent.push([name, new Headers((init || {}).headers).get("X-Moqui-Assist-Act") === "1"])
                const answer = (text, type) => Promise.resolve(new Response(text, { headers: { "Content-Type": type, "X-Moqui-In-Place": "true" } }))
                return name === "BoxOptions" ? answer("[]", "application/json") : answer(name !== "Box" ? "<p>" + name + "</p>" : "<p>The box</p>" + stays + (/two=/.test(String(input)) ? more : ""), "text/html")
            }
            fixtures.boxed = moqui.inPlace.component('<div id="aa"><m-dynamic-container id="aa-box" url="/apps/gallery/Box?one=1"></m-dynamic-container><m-link href="/apps/gallery/Box?one=1&two=2" load-id="aa-box">More of it</m-link></div>', "")
            const names = () => Array.from(new Set(sent.map((one) => one[0]))).sort().join()
            const quiet = (count) => until(() => sent.length >= count).then(() => wait(100)).then(() => { const now = [names(), sent.filter((one) => one[1]).length === sent.length, sent.some((one) => one[1])]; sent.length = 0; return now })
            const out = {}
            return show("boxed").then(() => quiet(2)).then((first) => {
                out.first = first
                out.same = document.querySelector("#aa-stays, #aa p")
                const act = page.belt(() => Array.from(document.querySelectorAll("#aa a")).find((one) => one.textContent.includes("More of it")).click())
                return quiet(4).then((marked) => { out.marked = marked; act.live = act.open = false })
            }).then(() => {
                out.same = out.same.isConnected
                // what the user asks of it then is theirs
                moqui.assist.vm.activeContainers["aa-box"].reload()
                return quiet(3)
            }).then((after) => { out.after = after; window.fetch = own; return show("scripted") }).then(() => out).finally(() => { window.fetch = own })
        })
        found.first == ["Box,BoxStays", false, false]
        found.same
        // the box, what was in it and stays, and what came with it: each is asked with the act's mark
        found.marked == ["Box,BoxNew,BoxOptions,BoxStays", true, true]
        found.after == ["Box,BoxNew,BoxStays", false, false]
    },
})

feature("the user's own save goes through in the middle of an act, and their key stops one", {
    expect() {
        page.evaluate(() => { screen_.open = ""; return until(() => !document.querySelector(".q-dialog")).then(() => until(() => stopped.concat(wrote).length === 1)).then(() => { wrote.length = 0; return true }) })
        page.press("Escape")
        page.getByLabel("User draft").click()
        page.keyboard.type("ab")
        // the act comes within the moment before the draft's save
        page.evaluate(() => {
            const page = moqui.assist.page, own = page.workedAt
            page.workedAt = () => 0
            moqui.assist.lastInputAt = 0
            return acts([["Shows all"]]).then((out) => until(() => wrote.length + stopped.length > 0).then(() => { page.workedAt = own; return [Object.values(out), wrote, stopped] }))
        }) == [["ok"], ["draft ab"], []]
        // what the act's own event asks at once may only read, and what comes a task later is the page's own
        page.evaluate(() => {
            const fetch = window.fetch
            setTimeout(() => post("later"), 0)
            const act = moqui.assist.page.belt(() => { post("at once"); Promise.resolve().then(() => 1).then(() => post("a promise later")) })
            return until(() => wrote.length + stopped.length === 4).then(() => [stopped.sort(), wrote.slice(1), act.refused, window.fetch === fetch])
        }) == [["a promise later", "at once"], ["later"], true, true]
        // whatever the telling took a screen for, what an act loads is fenced on the server: the screen it goes to is asked with the mark, and one
        // that writes as it is rendered (the terminal's grid keeps its entity as the user's latest) is refused that. The user's own navigation
        // after it has no mark
        page.evaluate(() => {
            const page = moqui.assist.page, vm = moqui.assist.vm
            asked.length = 0
            const goes = page.belt(() => vm.setUrl("/qapps/tools/Database/SpeedTest"))
            return page.ready(8000).then(() => until(() => !goes.pending)).then(() => {
                const marked = asked.some((one) => /SpeedTest/.test(one[0]) && one[1])
                const load = page.belt(() => { moqui.request("/apps/tools/Data/Grid.tui", { params: { entityName: "moqui.basic.LocalizedEntityField" } }).catch(() => null) })
                return until(() => load.pending).then(() => until(() => !load.pending)).then(() => { asked.length = 0; vm.setUrl("/qapps/gallery/List"); return page.ready(8000) })
                    .then(() => [marked, goes.refused, load.refused, asked.some((one) => /gallery\/List/.test(one[0])), asked.some((one) => one[1])])
            })
        }) == [true, false, true, true, false]
        page.evaluate(() => { window.held = show("declared").then(() => { moqui.assist.lastInputAt = 0; const own = moqui.assist.page.workedAt, at = Date.now(); moqui.assist.page.workedAt = () => (own() > at ? own() : 0); moqui.assist.page.pace.drawn = 900 }).then(() => act("Color", "select", "green")); return true })
        page.waitFor(() => Array.from(document.querySelectorAll(".q-menu .q-item")).some((one) => /Red/.test(one.textContent)))
        page.press("Escape")
        page.evaluate(() => held.then((found) => [found.problem, form("EditThing").fields.color])) == ["busy", "R"]
    },
})
