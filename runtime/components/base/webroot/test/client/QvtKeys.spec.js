// Keys of the qvt widgets, with Vue and Quasar in the page and real key events. Was js/qvt-keys-browser.test.js.
// The features have one page, whose app is made anew for each (loading the libraries takes longer than most of them).
spec({ server: false, timeout: 60, setupSpec() { openPage() } })

const states = "[{value:'AL',label:'Alabama'},{value:'AK',label:'Alaska'},{value:'AZ',label:'Arizona'}]"

let page = null

function openPage() {
    page = browser.newPage({viewport: {width: 1200, height: 900}, settleAfterAction: false})
    page.setContent(`<!doctype html><html><head>
        <link rel="stylesheet" href="/libs/quasar/quasar.prod.css">
        </head><body>
        <script src="/libs/vue/vue.global.prod.js"></script>
        <script src="/libs/quasar/quasar.umd.prod.js"></script>
        <script src="/js/MoquiLib.js"></script>
        <script src="/js/MoquiL10n.js"></script>
        <script src="/js/WebrootVue.qvt.js"></script>
        <script>
        // menus and dialogs open at once, and a server search goes 20 ms after a key
        [Quasar.QSelect, Quasar.QMenu, Quasar.QDialog].forEach((one) => { one.props.transitionDuration.default = 0; });
        moqui.qvt.components["m-drop-down"].props.serverDelay.default = 20;
        // a quick ENTER waits until no key came for 200 ms, twice as long as the search of the options in the page
        const waits = moqui.qvt.quickKeyWaits;
        moqui.qvt.quickKeyWaits = (loading, last, now) => waits(loading, last, now, 200);
        const own = { fetch: window.fetch, request: moqui.request, notifyMessages: moqui.notifyMessages, formAnswered: moqui.formAnswered, v2: moqui.qvt.formDefaultsV2 };
        let app = null;
        window.mountApp = (template, data, setup) => {
            if (app) { app.unmount(); document.getElementById("app").remove(); }
            const { fetch, v2, ...rest } = own;
            window.fetch = fetch;
            moqui.qvt.formDefaultsV2 = v2;
            Object.assign(moqui, rest);
            document.body.appendChild(Object.assign(document.createElement("div"), { id: "app" }));
            new Function(setup)();
            app = Vue.createApp({ data() { return data; }, template });
            app.use(Quasar);
            Object.keys(moqui.qvt.components).forEach((name) => app.component(name, moqui.qvt.components[name]));
            window.vm = app.mount("#app");
            window.lastKey = null;
        };
        document.addEventListener("keydown", (event) => { window.lastKey = { key: event.key, prevented: event.defaultPrevented }; });
        </script></body></html>`)
    page.waitFor(() => !!window.mountApp)
}

function mount(template, data, setup = "") {
    page.evaluate((given) => { mountApp(given.template, given.data, given.setup); return true }, { template, data, setup })
    page.waitFor(() => !!document.querySelector("#app input"))
    return page
}

function focusAt(page, index) {
    page.evaluate((index) => document.querySelectorAll("#app input")[index].focus(), index)
}

feature("an m-drop-down takes the typed match on a quick ENTER or TAB, and TAB moves on", {
    expect() {
        const page = mount(`<div><m-drop-down id="one" name="one" v-model="one" allow-empty :options="${states}"></m-drop-down>
            <m-drop-down id="two" name="two" v-model="two" allow-empty :options="${states}"></m-drop-down><input id="next"></div>`, { one: null, two: null })
        focusAt(page, 0)
        page.keyboard.type("Ariz")
        page.keyboard.press("Enter")
        page.waitFor(() => window.vm.one === "AZ")
        const afterEnter = page.evaluate(() => window.vm.one)
        focusAt(page, 1)
        page.keyboard.type("Alas")
        page.keyboard.press("Tab")
        page.waitFor(() => window.vm.two === "AK" && document.activeElement.id === "next")
        const afterTab = page.evaluate(() => ({ value: window.vm.two, focus: document.activeElement.id }))
        focusAt(page, 0)
        page.keyboard.type("Alab")
        // a pause after typing: the slow ENTER takes the match the search found
        page.getByRole("option", {name:"Alabama", exact:true}).waitFor()
        page.keyboard.press("Enter")
        page.waitFor(() => window.vm.one === "AL")
        const slowEnter = page.evaluate(() => window.vm.one)
        assert.equal(afterEnter, "AZ")
        assert.equal(afterTab.value, "AK")
        assert.equal(afterTab.focus, "next")
        assert.equal(slowEnter, "AL")
    },
})

feature("a date that is emptied has no value and not its mask, whatever its format: its form is as it was, it is asked for where it is required, and a date typed again goes on from the start", {
    expect() {
        const page = mount(`<m-form action="/x" :fields-initial="{day:'',turned:''}" v-slot="f"><m-date-time id="day" name="day" type="date" required v-model="f.fields.day"></m-date-time>
            <m-date-time id="turned" name="turned" type="date" format="D/M/YYYY" v-model="f.fields.turned"></m-date-time></m-form>`, {})
        const state = () => page.evaluate(() => { const form = moqui.screenForms[0]; return [form.fields.day, form.fields.turned, form.hasFieldsChanged] })
        const type = (id, text) => { page.evaluate((id) => { const el = document.getElementById(id); el.focus(); el.setSelectionRange(0, 0); return true }, id); page.keyboard.type(text) }
        for (const id of ["day", "turned"]) {
            type(id, "2")
            page.keyboard.press("Backspace")
        }
        assert.deepEqual(state(), ["", "", false])
        page.waitFor(() => document.getElementById("day").closest(".q-field").textContent.includes("Required"))
        page.evaluate(() => { document.getElementById("day").focus(); return true })
        page.keyboard.type("20261229")
        assert.deepEqual(state(), ["2026-12-29", "", true])
    },
})

feature("date keys step an m-date-time input; its q-date and q-time keep their own keys", {
    expect() {
        const page = mount(`<div><m-date-time id="day" name="day" type="date" v-model="day"></m-date-time>
            <m-date-time id="stamp" name="stamp" type="timestamp" label="From" v-model="stamp" :minute-step="15"></m-date-time>
            <m-date-time id="at" name="at" type="time" v-model="at"></m-date-time></div>`, { day: "2026-01-31", stamp: "2026-10-25 23:50", at: "" })
        const press = (index, key) => { focusAt(page, index); page.keyboard.press(key) }
        press(0, "m")
        const m = page.evaluate(() => window.vm.day)
        press(0, "Shift+Y")
        const shiftY = page.evaluate(() => window.vm.day)
        press(0, "ArrowUp")
        const up = page.evaluate(() => window.vm.day)
        press(0, "w")
        const w = page.evaluate(() => window.vm.day)
        press(0, "Control+d")
        const ctrlD = page.evaluate(() => [window.vm.day, window.lastKey.prevented])
        press(0, "h")
        const hOnDate = page.evaluate(() => window.vm.day)
        press(1, "i")
        const i = page.evaluate(() => window.vm.stamp)
        press(1, "Shift+H")
        const shiftH = page.evaluate(() => window.vm.stamp)
        press(2, "d")
        // d is not a time key, so the handler does not take it. A real key is then typed into Quasar's mask,
        // which a synthetic keydown never did; the model stays empty or the mask, not a clock time.
        const dOnEmptyTime = page.evaluate(() => window.vm.at)
        press(2, "t")
        const tTime = page.evaluate(() => /^\d\d:\d\d$/.test(window.vm.at))
        assert.equal(m, "2026-02-28")
        assert.equal(shiftY, "2025-02-28")
        assert.equal(up, "2025-03-01")
        assert.equal(w, "2025-03-08")
        assert.deepEqual(ctrlD, ["2025-03-08", false])
        assert.equal(hOnDate, "2025-03-08")
        assert.equal(i, "2026-10-26 00:05")
        assert.equal(shiftH, "2026-10-25 23:05")
        assert.ok(dOnEmptyTime === "" || dOnEmptyTime === "__:__", dOnEmptyTime)
        assert.equal(tTime, true)
        // timestamp is the XML schema's valid default; both picker buttons retain native keyboard and popup focus.
        assert.equal(page.getByRole("button", {name:"Choose date for From",exact:true}).count(), 1)
        assert.equal(page.getByRole("button", {name:"Choose time for From",exact:true}).count(), 1)
        assert.equal(page.getByRole("button", {name:"Choose time for day",exact:true}).count(), 0)
        assert.equal(page.getByRole("button", {name:"Choose date for at",exact:true}).count(), 0)
        const dateButton = page.getByRole("button", {name:"Choose date for From",exact:true})
        dateButton.press("Enter")
        page.waitFor(() => !!document.querySelector(".q-date"))
        page.keyboard.press("Escape")
        page.waitFor(() => !document.querySelector(".q-date") && document.activeElement.getAttribute("aria-label") === "Choose date for From")
        const timeButton = page.getByRole("button", {name:"Choose time for From",exact:true})
        timeButton.press("Space")
        page.waitFor(() => !!document.querySelector(".q-time"))
        page.keyboard.press("Escape")
        page.waitFor(() => !document.querySelector(".q-time") && document.activeElement.getAttribute("aria-label") === "Choose time for From")
        assert.equal(page.evaluate(() => window.vm.stamp), shiftH, "opening and cancelling either picker leaves the timestamp unchanged")
    },
})

feature("remote choices retain a selection through form renders and search pages, and clear it for changed dependencies", {
    expect() {
        const page = mount(`<div><m-drop-down id="remote" name="remote" v-model="fields.one" allow-empty server-search :server-min-length="0"
            options-url="/choices" :options="[]" :fields="fields" :depends-on="{organization:'organization'}"></m-drop-down>
            <m-drop-down id="dependent" name="dependent" v-model="fields.dependent" options-url="/choices" options-load-init
                :options="[]" :fields="fields" :depends-on="{organization:'organization'}"></m-drop-down>
            <m-drop-down id="known" name="known" v-model="fields.known" options-url="/choices" server-search options-load-init
                :options="[{value:'Q',label:'Q'}]" :fields="fields"></m-drop-down>
            <input id="reason" v-model="fields.reason"><input id="organization" v-model="fields.organization">
            <m-form ref="refusedForm" action="/ui099-refused" :fields-initial="{recipients:[]}" v-slot="form">
                <m-drop-down id="multiple-remote" name="recipients" label="Recipients" v-model="form.fields.recipients" multiple server-search
                    :server-min-length="0" options-url="/choices" :options="[]"></m-drop-down>
                <q-btn id="submit-recipients" type="submit" label="Submit recipients"></q-btn>
            </m-form></div>`,
            { fields: { one: null, dependent: null, known: "Q", reason: "", organization: "first" }, loading: 0, appRootPath: "", moquiSessionToken: "fixture-token" },
            `moqui.request = (url, init) => Promise.resolve({json: String(init.params.term || '').includes('Z') ? [{value:'Z',label:'Zebra'}]
                : [{value:'A',label:'Alpha'}].concat(init.params.selected === 'Q' ? [{value:'Q',label:'Quince'}] : [])});
            window.recipientPosts=[];window.recipientAnswer=null;
            const originalFetch=window.fetch;
            window.fetch=(url,init)=>{
                if(String(url)!=='/ui099-refused')return originalFetch(url,init);
                recipientPosts.push(init.body.getAll('recipients'));
                return Promise.resolve(new Response(JSON.stringify({errors:['Fixture refused; selection must remain']}),{headers:{'Content-Type':'application/json'}}));
            };
            moqui.notifyMessages=()=>true;
            moqui.formAnswered=(_form,answer)=>{window.recipientAnswer=answer;};`)
        page.evaluate(()=>{window.vm.getCsrfToken=()=>{};return true})
        // the label of the value a list starts with comes from the choices that are told which value is selected
        const knownLabel = () => page.evaluate(()=>document.querySelector("#known").closest(".q-field__native").textContent.trim())
        page.waitFor(()=>document.querySelector("#known").closest(".q-field__native").textContent.trim() === "Quince")
        assert.equal(page.evaluate(()=>window.vm.fields.known), "Q")
        page.locator("#remote").fill("Zebra")
        page.getByRole("option", {name:"Zebra",exact:true}).click()
        page.locator("#reason").fill("Reviewed selection")
        page.evaluate(()=>window.vm.$nextTick().then(()=>true))
        assert.equal(knownLabel(), "Quince", "the form rendered again with the same first option keeps the label")
        page.waitFor(()=>window.vm.fields.one === "Z")
        page.locator("#remote").fill("Alpha")
        page.getByRole("option", {name:"Alpha",exact:true}).waitFor()
        assert.equal(page.evaluate(()=>window.vm.fields.one),"Z")
        page.locator("#organization").fill("second")
        page.waitFor(()=>window.vm.fields.one === null)
        page.keyboard.press("Escape")
        // one with no empty choice takes the first of the options fetched for the change, and shows its label, not its key
        page.waitFor(()=>window.vm.fields.dependent === "A")
        assert.equal(page.evaluate(()=>document.querySelector("#dependent").closest(".q-field__native").textContent.trim()), "Alpha")

        // A multiple selection must be visible before submit, after a parent render, and after a refused save.
        const chipLabel = () => page.evaluate(()=>{
            const chip=document.querySelector('#multiple-remote').closest('.q-field').querySelector('.q-chip');
            return chip && chip.getBoundingClientRect().width>0 ? chip.textContent : '';
        })
        page.locator("#multiple-remote").fill("Zebra")
        page.getByRole("option", {name:"Zebra",exact:true}).click()
        page.keyboard.press("Escape")
        assert.ok(chipLabel().includes("Zebra"), "the selected label is visible before submission")
        assert.deepEqual(page.evaluate(()=>Array.from(document.querySelector('select[name="recipients"]').selectedOptions,option=>option.value)),["Z"])
        page.locator("#reason").fill("Reviewed both selections")
        assert.ok(chipLabel().includes("Zebra"), "an empty seed options array from the parent does not hide the selected label")
        page.locator("#submit-recipients").click()
        page.waitFor(()=>window.recipientAnswer && window.recipientAnswer.ok === false)
        assert.deepEqual(page.evaluate(()=>window.recipientPosts),[["Z"]], "the form posts the selected ID, not its label")
        assert.deepEqual(page.evaluate(()=>Array.from(window.vm.$refs.refusedForm.fields.recipients)),["Z"])
        assert.ok(chipLabel().includes("Zebra"), "a refused save retains the visible selected label")
        page.getByRole("button", {name:"Clear",exact:true}).press("Enter")
        page.waitFor(()=>!window.vm.$refs.refusedForm.fields.recipients || window.vm.$refs.refusedForm.fields.recipients.length === 0)
        assert.equal(chipLabel(), "", "clearing removes the visible selection")
    },
})

// Big-Reviews1 4.4 (Q14): a server search that may not be empty took the first row of any answer as its value, so opening
// a picker, or typing and leaving, chose a record nobody picked. With the new form defaults (qvt.formDefaultsV2, in force
// since the 4.3 sweep) only the one row an empty term answers is taken; the old answers still take the first.
feature("opening a server-search picker chooses nothing with the new form defaults, and the first row with the old", {
    expect() {
        const picker = (v2) => mount(`<div><m-drop-down id="pick" name="pick" v-model="fields.pick" server-search :server-min-length="0"
            options-url="/choices" :options="[]"></m-drop-down><m-drop-down id="only" name="only" v-model="fields.only" server-search
            :server-min-length="0" options-url="/one" :options="[]"></m-drop-down><m-drop-down id="bare" name="bare" v-model="fields.bare"
            allow-empty server-search options-url="/bare" :options="[]"></m-drop-down></div>`, { fields: { pick: null, only: null, bare: null } },
            `moqui.qvt.formDefaultsV2 = ${v2}; window.asked = [];
            moqui.request = (url, init) => (window.asked.push(url), Promise.resolve({json: url === '/one' || url === '/bare' ? [{value:'O',label:'Only'}]
                : String(init.params.term || '').includes('Z') ? [{value:'Z',label:'Zebra'}] : [{value:'A',label:'Alpha'},{value:'B',label:'Beta'}]}));`)
        const old = picker(false)
        // the list asks as it opens or not at all: by the time its menu shows it would have
        old.locator("#bare").click()
        old.waitFor(() => document.querySelector(".q-menu"))
        assert.ok(!old.evaluate(() => window.asked.includes("/bare")), "with no server-min-length the old default waits for a letter")
        old.keyboard.press("Escape")
        old.waitFor(() => !document.querySelector(".q-menu"))
        old.locator("#pick").click()
        old.getByRole("option", {name:"Alpha",exact:true}).waitFor()
        assert.equal(old.evaluate(() => window.vm.fields.pick), "A", "the old answers take the first row on opening")

        const page = picker(true)
        page.locator("#pick").click()
        page.getByRole("option", {name:"Beta",exact:true}).waitFor()
        assert.equal(page.evaluate(() => window.vm.fields.pick), null, "opening chooses nothing")
        page.locator("#pick").fill("Zebra")
        page.getByRole("option", {name:"Zebra",exact:true}).waitFor()
        assert.equal(page.evaluate(() => window.vm.fields.pick), null, "one row for a typed term is not taken either")
        page.keyboard.press("Escape")
        page.locator("#only").click()
        page.waitFor(() => window.vm.fields.only === "O")
        page.keyboard.press("Escape")
        // with no server-min-length the new default, 0, searches as the list opens
        page.locator("#bare").click()
        page.waitFor(() => window.asked.includes("/bare"))
    },
})
