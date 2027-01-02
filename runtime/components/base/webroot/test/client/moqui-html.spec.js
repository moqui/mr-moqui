// The pure functions of moqui-html.js, in the page. Was js/moqui-html.test.js.
// The module script is what the file assigns api.pure to. The client still starts on this document.
spec({ server: false, timeout: 60 })

browser.runInPage({
    scripts: [
        "/files/component/webroot/test/client/pages/moqui-html-module.js",
        "/js/moqui-html.js",
    ],
    test: "/files/component/webroot/test/client/pages/moqui-html.page.js",
})

// From Dialog.spec.js, merged here to share a spec run.
// The dialog of moqui-html.js: focus and which clicks close it. Was js/dialog-browser.test.js.

feature("a dialog focuses its first form field, not a Tom Select search, and closes on a backdrop click only", {
    expect() {
        const page = browser.newPage({ settleAfterAction: false, viewport: { width: 1440, height: 1000 } })
        // The body is taller than the dialog, so the dialog scrolls and a click on its scroll bar has the dialog as target.
        page.setContent(`<!doctype html><html data-theme="light">
            <link rel="stylesheet" href="/css/moqui-html.css">
            <button id="open" data-dialog="customer">New Customer</button>
            <dialog id="customer"><header><h4>New Customer</h4><button class="close" data-close>×</button></header>
                <div class="body"><div class="ts-wrapper"><div class="ts-control"><input name="generatedSearch"></div></div><input name="firstName"><div style="height:2000px"></div></div></dialog>
            <pre id="result"></pre>
            <script src="/js/moqui-html.js"></script>
            <script>
            document.addEventListener("DOMContentLoaded", () => {
                document.getElementById("open").click();
                const dialog = document.getElementById("customer");
                const rect = dialog.getBoundingClientRect();
                const focused = document.activeElement.name;
                dialog.dispatchEvent(new MouseEvent("click", { bubbles: true, clientX: rect.right - 2, clientY: rect.top + rect.height / 2 }));
                const staysOpenInside = dialog.open;
                dialog.dispatchEvent(new MouseEvent("click", { bubbles: true, clientX: 1, clientY: 1 }));
                document.getElementById("result").textContent = JSON.stringify({ focused, staysOpenInside, closesOutside: !dialog.open });
            });
            </script>`)
        const text = page.waitFor(() => {
            const node = document.getElementById("result")
            return node && node.textContent ? node.textContent : null
        })
        assert.deepEqual(JSON.parse(text), { focused: "firstName", staysOpenInside: true, closesOutside: true })
    },
})

// From DisabledControls.spec.js, merged here to share a spec run.
// Real DOM events and direct component calls must both respect disabled controls.

function exerciseDisabledControls() {
    const page = browser.newPage({ settleAfterAction: false })
    page.setContent(`<!doctype html><html><head>
        <link rel="stylesheet" href="/libs/quasar/quasar.prod.css"></head><body><div id="app"></div>
        <script src="/libs/vue/vue.global.prod.js"></script>
        <script src="/libs/quasar/quasar.umd.prod.js"></script>
        <script src="/js/MoquiLib.js"></script><script src="/js/MoquiL10n.js"></script>
        <script src="/js/WebrootVue.qvt.js"></script><script>
        window.calls = 0;
        moqui.request = () => { window.calls++; return Promise.resolve({json:{}}); };
        const app = Vue.createApp({
            data() { return {disabled:true}; },
            methods: { getLinkPath(path) { return path; }, setUrl() { window.calls++; } },
            template: '<div><m-link ref="link" id="link" href="/allowed" :disable="disabled">Go</m-link>' +
                '<m-form ref="form" action="/write" :disable="disabled" no-validate><input id="value"><button id="submit" type="submit">Save</button></m-form>' +
                '<m-form-link ref="formLink" action="/find" :disable="disabled" no-validate><input id="find"></m-form-link></div>'
        });
        app.use(Quasar);
        Object.keys(moqui.qvt.components).forEach(name => app.component(name, moqui.qvt.components[name]));
        window.vm = app.mount('#app');
        </script></body></html>`)
    page.waitFor(() => document.querySelector("#value"))
    page.evaluate(() => {
        document.querySelector("#link").click();
        document.querySelector("#submit").click();
        document.querySelector("#value").focus();
        window.vm.$refs.form.submitForm();
        window.vm.$refs.form.submitGo();
        window.vm.$refs.formLink.submitForm();
        window.vm.$refs.formLink.submitGo();
    })
    page.keyboard.press("Enter")
    // a form that takes one of these validates first, which is a few turns of the page
    page.evaluate(() => new Promise((done) => setTimeout(() => done(true), 30)))
    assert.equal(page.evaluate(() => window.calls), 0)
    assert.equal(page.evaluate(() => document.querySelector("#link").getAttribute("aria-disabled")), "true")
    assert.equal(page.evaluate(() => document.querySelector("#link").hasAttribute("href")), false)
    page.evaluate(() => { window.vm.disabled = false; })
    page.waitFor(() => document.querySelector("#link").hasAttribute("href"))
    page.evaluate(() => document.querySelector("#link").click())
    assert.equal(page.evaluate(() => window.calls), 1)
    page.close()
    return true
}

feature("disabled links and forms refuse clicks, keyboard and programmatic submission", {
    expect() {
        const passed = exerciseDisabledControls()
        assert.equal(passed, true)
    }
})

// From Download.spec.js, merged here to share a spec run.
// moqui.downloadData writes a blob link and revokes it. Was js/download-browser.test.js.

feature("inline chart CSV export preserves payload, filename and MIME type and cleans its object URL", {
    expect() {
        const page = browser.newPage({ settleAfterAction: false })
        page.setContent(`<!doctype html><html><button id="csv" onclick="moqui.downloadData('Name,Value\\nCafé,2\\n','report.csv','text/csv')">Get CSV</button><pre id="result"></pre>
            <script>
            const state = {}; let blob;
            URL.createObjectURL = (value) => { blob = value; return "blob:fixture"; };
            URL.revokeObjectURL = (value) => { state.revoked = value; };
            HTMLAnchorElement.prototype.click = function () { state.filename = this.download; state.url = this.href; state.attached = this.isConnected; };
            window.addEventListener("error", (event) => { state.error = event.message; });
            </script>
            <script src="/js/moqui-html.js"></script>
            <script>
            document.getElementById("csv").click();
            setTimeout(async () => {
                if (blob) { state.type = blob.type; state.text = await blob.text(); }
                state.links = document.querySelectorAll("a[download]").length;
                document.getElementById("result").textContent = JSON.stringify(state);
            }, 100);
            </script>`)
        const text = page.waitFor(() => {
            const node = document.getElementById("result")
            return node && node.textContent ? node.textContent : null
        })
        assert.deepEqual(JSON.parse(text), {
            filename: "report.csv", url: "blob:fixture", attached: true, revoked: "blob:fixture",
            type: "text/csv", text: "Name,Value\nCafé,2\n", links: 0,
        })
    },
})

// From HeadClient.spec.js, merged here to share a spec run.
// Header.html.fancy loads moqui-html.js in the head without defer. Was js/head-client-browser.test.js.

feature("the html client in the head has moqui.request while the body parses and binds the page after", {
    expect() {
        const page = browser.newPage({ settleAfterAction: false })
        page.setContent(`<!doctype html><html><head><meta name="moquiSessionToken" content="initial"><script>
            window.calls = [];
            window.fetch = (url, options) => { calls.push({ url, credentials: options.credentials }); return Promise.resolve(new Response("[]", { headers: { "Content-Type": "application/json" } })); };
            </script><script src="/js/moqui-html.js"></script></head><body>
            <button data-dialog="detail">Details</button><dialog id="detail">Loaded</dialog><pre id="result"></pre><script>
            const before = { request: typeof moqui.request, ready: document.readyState, bound: document.documentElement.classList.contains("js") };
            const answer = moqui.request("/calendar/events");
            document.addEventListener("DOMContentLoaded", () => { setTimeout(async () => { await answer; document.querySelector("button").click();
                document.getElementById("result").textContent = JSON.stringify({ before, calls, bound: document.documentElement.classList.contains("js"), opened: document.querySelector("dialog").open }); }, 0); }, { once: true });
            </script></body></html>`)
        const text = page.waitFor(() => {
            const node = document.getElementById("result")
            return node && node.textContent ? node.textContent : null
        })
        const result = JSON.parse(text)
        assert.deepEqual(result.before, { request: "function", ready: "loading", bound: false })
        assert.deepEqual(result.calls, [{ url: "/calendar/events", credentials: "same-origin" }])
        assert.equal(result.bound, true)
        assert.equal(result.opened, true)
    },
})

// From InlineSelect.spec.js, merged here to share a spec run.
// An inline remote select sizes to its options. Was js/inline-select-browser.test.js.

feature("inline remote options set the natural width and resize after a dependency changes", {
    expect() {
        const page = browser.newPage({ settleAfterAction: false, viewport: { width: 1440, height: 1000 } })
        page.setContent(`<!doctype html><html data-theme="light">
            <link rel="stylesheet" href="/css/moqui-html.css">
            <link rel="stylesheet" href="/libs/tom-select/tom-select.css">
            <form><select id="country" name="country"><option value="USA">USA</option><option value="CAN">Canada</option></select>
            <div style="width:840px;padding:0 15px"><div class="field big-row"><label>State</label><div class="widget">
                <div class="big-item"><div class="field"><div class="widget"><select id="state" name="state" data-ts="remote" data-url="/states" data-depends='[["country","country"]]'><option selected value="USA_CO">CO - Colorado</option></select></div></div></div>
                <div class="big-item"><div class="field"><div class="widget"><select id="search" data-ts="remote" data-search><option>A</option></select></div></div></div>
            </div></div><div class="field"><label>Owner</label><div class="widget"><select id="owner" data-ts="remote"><option>A</option></select></div></div></div></form>
            <pre id="result"></pre>
            <script>
            const responses = { USA: [{ value: "USA_FM", label: "FM - Federated States of Micronesia" }, { value: "USA_CO", label: "CO - Colorado" }], CAN: [{ value: "CAN_BC", label: "BC - British Columbia" }] };
            let calls = 0;
            window.fetch = (url, options) => { calls++; const country = new URLSearchParams(options.body).get("country"); return Promise.resolve({ ok: true, headers: new Headers(), text: () => Promise.resolve(JSON.stringify(responses[country])) }); };
            </script>
            <script src="/libs/tom-select/tom-select.complete.min.js"></script>
            <script src="/js/moqui-html.js"></script>
            <script>
            const metric = () => { const select = document.getElementById("state"); return { width: select.tomselect.wrapper.getBoundingClientRect().width, value: select.value, count: Object.keys(select.tomselect.options).filter(Boolean).length, submitted: new FormData(document.querySelector("form")).get("state") }; };
            const natural = () => { const s = document.createElement("select"); s.style.cssText = "position:absolute;width:auto;min-width:0;max-width:none;padding:0;border:1px solid;font:" + getComputedStyle(document.getElementById("state")).font;
                for (const o of document.getElementById("state").options) s.appendChild(new Option(o.text, o.value)); document.body.appendChild(s); const w = s.getBoundingClientRect().width; s.remove(); return w; };
            setTimeout(() => {
                const initial = metric(), expected = natural();
                const owner = document.getElementById("owner").tomselect.wrapper.getBoundingClientRect().width;
                const ownerWidget = document.getElementById("owner").closest(".widget").clientWidth;
                const search = document.getElementById("search").tomselect.wrapper.style.width;
                document.getElementById("country").value = "CAN"; document.getElementById("country").dispatchEvent(new Event("change"));
                setTimeout(() => { document.getElementById("result").textContent = JSON.stringify({ initial, expected, owner, ownerWidget, search, updated: metric(), calls, temporarySelects: document.querySelectorAll("select[aria-hidden=true]").length }); }, 50);
            }, 50);
            </script>`)
        const text = page.waitFor(() => {
            const node = document.getElementById("result")
            return node && node.textContent ? node.textContent : null
        })
        const result = JSON.parse(text)
        assert.ok(Math.abs(result.initial.width - (result.expected + 24)) < 0.5, JSON.stringify(result))
        assert.ok(result.initial.width > 200)
        assert.equal(result.initial.value, "USA_CO")
        assert.equal(result.initial.submitted, "USA_CO")
        assert.equal(result.initial.count, 2)
        assert.ok(result.updated.width < result.initial.width)
        assert.ok(result.updated.width >= 60)
        assert.equal(result.updated.value, "CAN_BC")
        assert.equal(result.updated.submitted, "CAN_BC")
        assert.equal(result.updated.count, 1)
        assert.ok(result.owner > 600, JSON.stringify(result))
        assert.equal(result.search, "")
        assert.equal(result.calls, 2)
        assert.equal(result.temporarySelects, 0)
    },
})

// A remote of a transition declared method="get" answered 405 to the POST the html client always sent: the renderer marks it
// data-method="get" (ScreenHtml.js remote) and the options, a default and a display's text are then asked with GET, the
// parameters in the query; any other remote is posted as before.
feature("remote options of a GET-only transition are asked with GET and the others posted", {
    expect() {
        const page = browser.newPage({ settleAfterAction: false })
        page.setContent(`<!doctype html><html data-theme="light">
            <form><select id="facility" name="facility" data-ts="remote" data-url="/apps/mfg/getFacilities" data-method="get" data-params='{"ownerPartyId":"ORG A"}'><option>A</option></select>
            <select id="status" name="status" data-ts="remote" data-url="/apps/mfg/getStatuses" data-params='{"statusTypeId":"WE"}'><option>A</option></select>
            <select id="party" name="party" data-ts="ac" data-label="load" data-url="/apps/mfg/getParties"><option value="F1" selected>F1</option></select>
            <input id="due" name="due" data-default data-url="/apps/mfg/getDue" data-method="get">
            <textarea id="empty" data-default data-url="/apps/mfg/getText"></textarea><textarea id="typed" data-default data-url="/apps/mfg/getText">Typed</textarea></form>
            <script>
            window.asked = [];
            window.fetch = (url, options) => { asked.push({ url: String(url), method: options.method || "GET", body: options.body || null });
                return Promise.resolve({ ok: true, headers: new Headers(), text: () => Promise.resolve('[{"value":"F1","label":"Main"}]') }); };
            </script>
            <script src="/libs/tom-select/tom-select.complete.min.js"></script>
            <script src="/js/moqui-html.js"></script>`)
        page.waitFor(() => window.asked && asked.filter((item) => !item.url.endsWith("getParties")).length >= 5 && document.getElementById("empty").value)
        assert.equal(page.evaluate(() => document.getElementById("typed").value), "Typed", "a text area keeps what it has")
        const asked = page.evaluate(() => asked.filter((item) => !/getText|getParties/.test(item.url)).sort((a, b) => a.url.localeCompare(b.url)))
        assert.deepEqual(asked.map((item) => [item.method, item.url, item.body === null]), [
            ["GET", "/apps/mfg/getDue", true],
            ["GET", "/apps/mfg/getFacilities?ownerPartyId=ORG%20A&term=", true],
            ["POST", "/apps/mfg/getStatuses", false]])
        asked[2].body.includes("statusTypeId=WE")
        // the label of the value a list starts with is asked for by that value, as the server's render does
        page.waitFor(() => { const party = document.getElementById("party").tomselect; return party && party.options.F1.text === "Main" })
        assert.ok(page.evaluate(() => asked.some((item) => item.url.endsWith("getParties") && /term=F1&selected=F1/.test(item.body))))
    },
})

// From TablePopup.spec.js, merged here to share a spec run.
// Menus and drop-downs in a sideways-scrolling table. Was js/table-popup-browser.test.js.

feature("a menu and a drop-down in a scrolling table open outside it, and the menu closes when the table scrolls", {
    expect() {
        const options = Array.from({ length: 12 }, (_, i) => `<option value="${i}">Option ${i}</option>`).join("")
        const page = browser.newPage({ settleAfterAction: false, viewport: { width: 1000, height: 800 } })
        page.setContent(`<!doctype html><html data-theme="light">
            <link rel="stylesheet" href="/css/moqui-html.css">
            <link rel="stylesheet" href="/libs/tom-select/tom-select.css">
            <div style="width:500px"><div class="table-wrap" id="wrap"><table class="form-list" style="width:900px"><tbody><tr>
                <td><details class="menu" id="menu"><summary data-btn="primary">Actions</summary><ul><li><a href="#one">One</a></li><li><a href="#two">Two</a></li><li><a href="#three" id="last">Three</a></li></ul></details></td>
                <td><select id="pick" data-ts="select">${options}</select></td><td style="width:600px">Wide</td></tr></tbody></table></div></div>
            <pre id="result"></pre>
            <script src="/libs/tom-select/tom-select.complete.min.js"></script>
            <script src="/js/moqui-html.js"></script>
            <script>
            setTimeout(() => {
                const menu = document.getElementById("menu"); menu.open = true;
                setTimeout(() => {
                    const rect = document.getElementById("last").getBoundingClientRect();
                    const menuVisible = document.elementFromPoint(rect.x + rect.width / 2, rect.y + rect.height / 2) === document.getElementById("last");
                    const pick = document.getElementById("pick").tomselect; pick.open();
                    const dropdownOnBody = pick.dropdown.parentElement === document.body;
                    const wrap = document.getElementById("wrap"); wrap.scrollLeft = 50; wrap.dispatchEvent(new Event("scroll"));
                    setTimeout(() => { document.getElementById("result").textContent = JSON.stringify({ menuVisible, dropdownOnBody, menuClosed: !menu.open, scrolls: wrap.scrollWidth > wrap.clientWidth }); }, 50);
                }, 20);
            }, 50);
            </script>`)
        const text = page.waitFor(() => {
            const node = document.getElementById("result")
            return node && node.textContent ? node.textContent : null
        })
        assert.deepEqual(JSON.parse(text), { menuVisible: true, dropdownOnBody: true, menuClosed: true, scrolls: true })
    },
})

// visible-when and require-when of the html mode (moqui-form-when.js; docs/ui/Db-Forms.md): a box shows and its inputs
// are required while the rule holds, a hidden box's input is not required, and a hidden field counts as empty.
feature("a field's box shows and is required by the value of another field of its form", {
    expect() {
        const page = browser.newPage({ settleAfterAction: false, viewport: { width: 800, height: 600 } })
        const rule = (field, operator, values) => JSON.stringify({ form: "F", field, operator, values }).replace(/"/g, "&quot;")
        page.setContent(`<!doctype html><html data-theme="light">
            <form id="F"><select name="kind" id="kind"><option value="A">A</option><option value="B">B</option></select>
            <div class="field" id="serialBox" data-require-when="${rule("kind", "equals", ["B"])}"><label>Serial</label><div class="widget"><input name="serial" id="serial"></div></div>
            <div class="field" id="noteBox" data-visible-when="${rule("kind", "not-equals", ["A"])}" data-require-when="${rule("kind", "not-empty", [""])}"><label>Note</label><div class="widget"><input name="note" id="note" value="x"></div></div>
            <div class="field" id="extraBox" data-visible-when="${rule("note", "not-empty", [""])}"><label>Extra</label><div class="widget"><input name="extra"></div></div>
            </form><pre id="result"></pre>
            <script src="/js/moqui-form-when.js"></script>
            <script>
            document.addEventListener("DOMContentLoaded", () => {
                const state = () => ({ note: !document.getElementById("noteBox").hidden, extra: !document.getElementById("extraBox").hidden,
                    serial: document.getElementById("serial").required, noteRequired: document.getElementById("note").required,
                    marked: document.getElementById("serialBox").hasAttribute("data-required") });
                const first = state();
                const kind = document.getElementById("kind"); kind.value = "B"; kind.dispatchEvent(new Event("change", { bubbles: true }));
                document.getElementById("result").textContent = JSON.stringify({ first, second: state() });
            });
            </script>`)
        const text = page.waitFor(() => {
            const node = document.getElementById("result")
            return node && node.textContent ? node.textContent : null
        })
        assert.deepEqual(JSON.parse(text), {
            first: { note: false, extra: false, serial: false, noteRequired: false, marked: false },
            second: { note: true, extra: true, serial: true, noteRequired: true, marked: true },
        })
    },
})

// A form of a transition that needs a recent sign-in (form-single @recent-auth): the user confirms it is them before the form is
// sent, so its file goes once and is still chosen after a cancel. The server's check is tools' SnapshotRecentAuth.
const reauthStub = `
    window.sent = []; window.passwords = []; window.age = 1000;
    window.answer = (value) => Promise.resolve(new Response(JSON.stringify(value), {status: 200, headers: {"Content-Type": "application/json"}}));
    window.take = (data) => { const file = data.get("snapshotFile"); window.sent.push((file && file.name) + ":" + (file && file.size)); };
    window.fetch = (url, init) => {
        if (url === "/ReAuth/check") return answer({recent: age <= 300, authAgeSeconds: age, method: "password"});
        if (url === "/ReAuth/password") {
            const password = JSON.parse(init.body).password; passwords.push(password);
            if (password === "right") age = 0;
            return answer(password === "right" ? {reauthenticated: true} : {errors: "The password is not valid"});
        }
        take(init.body);
        return answer({});
    };
    window.choose = () => { const list = new DataTransfer(); list.items.add(new File(["a zip"], "whole.zip")); document.querySelector("#file").files = list.files; };`
const htmlForm = `<!doctype html><html><head><meta name="moquiSessionToken" content="token"><script>${reauthStub}</script><script src="/js/moqui-html.js"></script></head>
    <body><dialog id="upload"><form id="form" method="post" action="/upload" enctype="multipart/form-data" data-recent-auth>
        <input type="file" name="snapshotFile" id="file"><button id="submit" type="submit">Upload</button></form></dialog>
    <script>document.querySelector("#upload").showModal();
        document.addEventListener("submit", (event) => { if (event.target.id === "form") { event.preventDefault(); take(new FormData(event.target)); } });</script></body></html>`
const qvtForm = `<!doctype html><html><head><link rel="stylesheet" href="/libs/quasar/quasar.prod.css"></head><body><div id="app"></div>
    <script src="/libs/vue/vue.global.prod.js"></script><script src="/libs/quasar/quasar.umd.prod.js"></script>
    <script src="/js/MoquiLib.js"></script><script src="/js/MoquiL10n.js"></script><script src="/js/WebrootVue.qvt.js"></script><script src="/js/WebrootReAuth.js"></script>
    <script>${reauthStub}
    Quasar.QDialog.props.transitionDuration.default = 0;
    const app = Vue.createApp({
        data() { return {appRootPath: "", moquiSessionToken: "token", loading: 0}; },
        methods: { getCsrfToken() {}, setUrl() {}, getLinkPath(path) { return path; } },
        template: '<m-form action="/upload" recent-auth no-validate><input type="file" name="snapshotFile" id="file"><button id="submit" type="submit">Upload</button></m-form>'
    });
    app.use(Quasar);
    Object.keys(moqui.qvt.components).forEach(name => app.component(name, moqui.qvt.components[name]));
    app.mount("#app");</script></body></html>`

/** The "Confirm it is you" step of a page, whose dialogs are `dialog`: a button pressed, and a password given. */
const confirmStep = (page, dialog) => {
    const press = (label) => page.evaluate(([selector, text]) => {
        Array.from(document.querySelectorAll(selector + " button")).find((button) => button.textContent.trim() === text).click()
    }, [dialog, label])
    const asked = () => page.waitFor((selector) => !!document.querySelector(selector + " input[type=password]"), { arg: dialog })
    const answer = (password) => {
        asked()
        page.evaluate(([selector, text]) => {
            const input = document.querySelector(selector + " input[type=password]")
            input.value = text
            input.dispatchEvent(new Event("input", { bubbles: true }))
        }, [dialog, password])
        page.waitFor((selector) => !Array.from(document.querySelectorAll(selector + " button")).find((button) => button.textContent.trim() === "Confirm").disabled, { arg: dialog })
        press("Confirm")
    }
    const cancel = () => {
        asked()
        press("Cancel")
        page.waitFor((selector) => !document.querySelector(selector), { arg: dialog })
    }
    return { answer, cancel }
}
/** What a page's form does with its file through a cancel, a wrong password and the right one. */
const confirmThenSend = (content, dialog) => {
    const page = browser.newPage({ settleAfterAction: false })
    page.setContent(content)
    page.waitFor(() => document.querySelector("#file"))
    const { answer, cancel } = confirmStep(page, dialog)
    page.evaluate(() => { window.choose(); document.querySelector("#submit").click() })
    cancel()
    const cancelled = page.evaluate(() => [window.sent.length, document.querySelector("#file").files.length].join())
    page.evaluate(() => document.querySelector("#submit").click())
    answer("wrong")
    page.waitFor(() => window.passwords.length === 1)
    page.waitFor((selector) => (document.querySelector(selector) || { textContent: "" }).textContent.includes("The password is not valid"), { arg: dialog })
    const refused = page.evaluate(() => window.sent.length)
    answer("right")
    page.waitFor(() => window.sent.length > 0)
    const sent = page.evaluate(() => window.sent.join())
    page.close()
    return { cancelled, refused, sent }
}

feature("in the html mode a form that needs a recent sign-in asks before it sends its file, once", {
    when() { return confirmThenSend(htmlForm, "dialog[aria-label]") },
    then({ cancelled, refused, sent }) {
        cancelled == "0,1"
        refused == 0
        sent == "whole.zip:5"
    },
})

feature("in the qvt mode a form that needs a recent sign-in asks before it sends its file, once", {
    when() { return confirmThenSend(qvtForm, ".q-dialog") },
    then({ cancelled, refused, sent }) {
        cancelled == "0,1"
        refused == 0
        sent == "whole.zip:5"
    },
})

const htmlMeanwhile = htmlForm.replace('<input type="file"', '<input type="hidden" name="rowId" value="R1"><input type="file"').replace("<body>", '<body><a id="link" href="#first" data-recent-auth>Download</a>')
feature("in the html mode what was changed on the page while the user confirmed who they are is not sent, nor a link followed that leads elsewhere, and the user is told", {
    when() {
        const page = browser.newPage({ settleAfterAction: false })
        page.setContent(htmlMeanwhile)
        page.waitFor(() => document.querySelector("#file"))
        const { answer } = confirmStep(page, "dialog[aria-label]")
        const meanwhile = (press, change) => {
            page.evaluate(() => { window.age = 1000 })
            page.evaluate(press)
            page.waitFor(() => !!document.querySelector("dialog[aria-label] input[type=password]"))
            page.evaluate(change)
            answer("right")
            page.waitFor(() => (document.querySelector("#toasts") || { textContent: "" }).textContent.includes("This page was changed after you opened the dialog."))
            return page.evaluate(() => { document.querySelector("#toasts").replaceChildren(); return window.sent.length + location.hash })
        }
        const out = [meanwhile(() => { window.choose(); document.querySelector("#submit").click() }, () => { document.querySelector("[name=rowId]").value = "R2" }),
            meanwhile(() => document.querySelector("#link").click(), () => { document.querySelector("#link").href = "#second" })]
        page.close()
        return { out: out.join() }
    },
    then({ out }) {
        out == "0,0"
    },
})

// A link to a download that needs a recent sign-in (link @recent-auth): followed once the user confirmed, and at once while
// that holds.
const guardedLink = '<a id="link" href="#saved" data-recent-auth>Download</a>'
const htmlLink = `<!doctype html><html><head><meta name="moquiSessionToken" content="token"><script>${reauthStub}</script><script src="/js/moqui-html.js"></script></head>
    <body>${guardedLink}</body></html>`
const qvtLink = qvtForm.replace(/template: '.*'/, () => "template: '" + guardedLink + "'")
    .replace('app.mount("#app")', 'document.addEventListener("click", moqui.qvt.onRecentAuthClick, true); app.mount("#app")')
const confirmThenFollow = (content, dialog) => {
    const page = browser.newPage({ settleAfterAction: false })
    page.setContent(content)
    page.waitFor(() => document.querySelector("#link"))
    const { answer, cancel } = confirmStep(page, dialog)
    const click = () => page.evaluate(() => document.querySelector("#link").click())
    const followed = () => page.evaluate(() => window.location.hash)
    click()
    cancel()
    const cancelled = followed()
    click()
    answer("right")
    page.waitFor(() => window.location.hash === "#saved")
    page.evaluate(() => { window.location.hash = "" })
    click()
    page.waitFor(() => window.location.hash === "#saved")
    const asked = page.evaluate(() => window.passwords.length)
    page.close()
    return { cancelled, asked }
}

feature("a #mode link that needs a recent sign-in is followed once the user confirmed", {
    where: [
        { mode: "html", content: htmlLink, dialog: "dialog[aria-label]" },
        { mode: "qvt", content: qvtLink, dialog: ".q-dialog" },
    ],
    when({ content, dialog }) { return confirmThenFollow(content, dialog) },
    then({ cancelled, asked }) {
        cancelled == ""
        asked == 1
    },
})

feature("a pushed notification's toast has its link when it is one a page may follow, else its title alone", {
    when() {
        const page = browser.newPage({ settleAfterAction: false })
        page.setContent(`<!doctype html><html><head><meta name="moqui-notify" content="/notws"><script>
            window.WebSocket = class { constructor() { window.socket = this; } send() {} };</script><script src="/js/moqui-html.js"></script></head>
            <body><div id="toasts"></div></body></html>`)
        page.waitFor(() => window.socket && window.socket.onmessage)
        const shown = (link) => page.evaluate((link) => {
            window.socket.onmessage({ data: JSON.stringify({ title: "Ready", type: "info", showAlert: true, link }) })
            const toast = document.querySelector("#toasts").lastElementChild
            const anchor = toast.querySelector("a[href]")
            return { said: toast.textContent.includes("Ready"), href: anchor ? anchor.getAttribute("href") : null }
        }, link)
        const out = { path: shown("/apps/x"), web: shown("https://example.com/a"), script: shown("javascript:void(0)") }
        page.close()
        return out
    },
    then({ path, web, script }) {
        path.said && path.href == "/apps/x"
        web.href == "https://example.com/a"
        script.said && script.href == null
    },
})

// A page's own request with `reauth` (moqui.request: the SQL Runner, the data grid, ETL, the conf editor), which no form asks for:
// an answer refused for want of a recent sign-in asks, and the request is sent once more; a cancel gives the page the refusal.
const qvtRequest = qvtForm.replace("take(init.body);", () => `sent.push(url); (window.said = window.said || []).push(String(init.body));
        if (age > 300) return Promise.resolve(new Response('{"errors": "Confirm it is you"}', {status: 401, headers: {"Content-Type": "application/json", "X-Moqui-Reauth": "required"}}));`)
feature("a page's request that is refused for want of a recent sign-in asks and is sent once more, a cancel giving the refusal", {
    when() {
        const page = browser.newPage({ settleAfterAction: false })
        page.setContent(qvtRequest)
        page.waitFor(() => window.moqui && moqui.reauth && document.querySelector("#file"))
        const { answer, cancel } = confirmStep(page, ".q-dialog")
        const run = () => page.evaluate(() => {
            window.outcome = ""
            const params = { a: "b" }
            moqui.request("/run", { method: "POST", params, reauth: true })
                .then((response) => { window.outcome = "ran " + response.status }, (refusal) => { window.outcome = "refused " + refusal.json.errors })
            // the page goes on meanwhile: what is sent again is what was asked for
            params.a = "c"
        })
        const outcome = () => page.waitFor(() => window.outcome || null)
        run()
        cancel()
        const cancelled = outcome() + ", sent " + page.evaluate(() => window.sent.length)
        run()
        answer("right")
        const confirmed = outcome() + ", sent " + page.evaluate(() => window.sent.length)
        run()
        const recent = outcome() + ", sent " + page.evaluate(() => window.sent.length)
        const said = page.evaluate(() => window.said)
        page.close()
        return { cancelled, confirmed, recent, said }
    },
    then({ cancelled, confirmed, recent, said }) {
        said == ["a=b", "a=b", "a=b", "a=b"]
        cancelled == "refused Confirm it is you, sent 1"
        confirmed == "ran 200, sent 3"
        recent == "ran 200, sent 4"
    },
})

// The html client's part of what WebrootVue.qvt.fields.spec.js checks of m-form and of a number input.
feature("in the html mode a refusal is shown at the field its code names, else as a message, and a number input refuses a comma", {
    expect() {
        const page = browser.newPage({ settleAfterAction: false })
        page.allowProblems(/status of 400|notification: (Give a reason|Choose a facility|The order is closed)/)
        page.setContent(`<!doctype html><html lang="en-US"><head><meta name="moquiSessionToken" content="initial"><meta name="moqui-comma" content="Sin coma"><script>
            const body = { errors: "Write a title\\nGive a reason\\nChoose a facility\\nThe order is closed", fieldRefusals: [
                { field: "title", message: "Write a title" }, { field: "reason", message: "Give a reason" }, { field: "facilityId", message: "Choose a facility" }] };
            window.fetch = () => Promise.resolve(new Response(JSON.stringify(body), { status: 400, headers: { "Content-Type": "application/json" } }));
            </script><script src="/js/moqui-html.js"></script></head><body>
            <form id="edit" action="/edit" method="post" data-bg>
                <div class="field"><label for="title">Title</label><div class="widget"><input id="title" name="title"></div></div>
                <div class="field" style="display:none"><div class="widget"><input name="reason"></div></div>
                <div class="field"><label for="amount">Amount</label><div class="widget"><input id="amount" name="amount" type="number" step="any"></div></div>
                <button>Save</button></form></body></html>`)
        page.waitFor(() => document.documentElement.classList.contains("js"))
        const toasts = () => page.evaluate(() => Array.from(document.querySelectorAll("#toasts .alert"), (one) => one.textContent.replace("\u00d7", "")))
        for (let sent = 1; sent <= 2; sent++) {
            page.locator("#edit button").click()
            page.waitFor((count) => document.querySelectorAll("#toasts .alert").length === count, { arg: 3 * sent })
            assert.deepEqual(toasts().slice(-3), ["Give a reason", "Choose a facility", "The order is closed"])
            assert.deepEqual(page.evaluate(() => Array.from(document.querySelectorAll(".field-error"), (one) => one.textContent)), ["Write a title"])
        }
        page.evaluate(() => { document.querySelector("#toasts").replaceChildren(); return true })
        page.locator("#amount").click()
        page.keyboard.type("1,5")
        assert.equal(page.evaluate(() => document.querySelector("#amount").value), "15")
        assert.deepEqual(toasts(), ["Sin coma"], "in the page's words")
        const goes = () => {
            page.evaluate(() => { window.sent = 0; window.fetch = () => { sent++; return new Promise(() => {}) }; return true })
            page.locator("#edit button").click()
            return page.evaluate(() => new Promise((resolve) => setTimeout(() => resolve(sent > 0), 100)))
        }
        assert.equal(goes(), false, "15 was not meant")
        // held again when it can be corrected again, and named where it is in a closed part of the page
        const held = (change) => page.evaluate((change) => {
            const box = document.querySelector("#amount").closest(".field")
            box.toggleAttribute("data-visible-when", change === "when")
            box.hidden = change === "when" || change === "closed"
            document.querySelector("#amount").disabled = change === "off"
            document.querySelector("#toasts").replaceChildren()
            document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "Shift", bubbles: true }))
            return !document.querySelector("#edit").checkValidity()
        }, change)
        assert.deepEqual([held("when"), held(""), held("off"), held("")], [false, true, false, true])
        assert.deepEqual([held("closed"), toasts(), held("")], [true, ["Amount: Sin coma"], true])
        page.locator("#amount").click()
        page.keyboard.press("End")
        page.keyboard.press("ArrowUp")
        assert.equal(goes(), false, "a step")
        page.locator("#amount").click()
        page.keyboard.press("End")
        page.keyboard.press("Backspace")
        page.keyboard.type(".5")
        assert.equal(page.evaluate(() => document.querySelector("#amount").value), "1.5")
        assert.equal(goes(), true)
    },
})

// After a redirect the page's header has a line for each, and the form macros have written the ones of its fields by the field.
feature("in the html mode a line of the header goes when its error is seen at a field, and stays when the field is hidden or not there", {
    expect() {
        const page = browser.newPage({ settleAfterAction: false })
        page.allowProblems(/notification: (Title|Reason|Note|Facility) at/)
        const line = (field, text) => `<div class="alert" data-type="danger" data-field="${field}" data-form="" role="alert">${text}</div>`
        const box = (name, style) => `<div class="field" data-invalid style="${style}"><div class="widget"><input name="${name}"><div class="field-error">No</div></div></div>`
        page.setContent(`<!doctype html><html lang="en-US"><head><script src="/js/moqui-html.js"></script></head><body>
            ${line("title", "Title")}${line("reason", "Reason")}${line("dialogNote", "Note")}${line("facilityId", "Facility")}
            <form>${box("title", "")}${box("reason", "display:none")}</form><dialog><form>${box("dialogNote", "")}</form></dialog></body></html>`)
        page.waitFor(() => document.documentElement.classList.contains("js"))
        assert.deepEqual(page.evaluate(() => Array.from(document.querySelectorAll(".alert"), (one) => one.textContent)), ["Reason", "Note", "Facility"])
    },
})
