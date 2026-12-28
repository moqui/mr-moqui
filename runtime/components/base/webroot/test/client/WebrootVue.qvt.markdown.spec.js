// m-markdown on the vendored Marked, in the page. Was js/WebrootVue.qvt.markdown.test.js.
// The marked UMD installs globalThis.marked. WebrootVue.qvt.js does not start the app on this page.
spec({ server: false, timeout: 60 })

feature("code editor names reach the editable content, restored buffers and the plain-text fallback", {
    expect() {
        const page = browser.newPage({settleAfterAction: false})
        page.allowProblems(/The code editor could not load; editing as plain text[\s\S]*fixture bundle unavailable/)
        page.setContent(`<!doctype html><html><head><link rel="stylesheet" href="/libs/quasar/quasar.prod.css"></head><body><div id="app">
            <section id="field"><m-text-area editor-type="code" name="description" language="json" :label="label" v-model="content"></m-text-area></section>
            <m-code-editor v-if="showBuffer" ref="buffer" id="buffer" state-key="name-fixture" :aria-label="bufferLabel" :aria-labelledby="labelledby" v-model="buffer"></m-code-editor>
            <span id="buffer-heading">Related source</span><m-code-editor id="unnamed" model-value="unnamed"></m-code-editor>
            </div><div id="fallback"></div>
            <script src="/libs/vue/vue.global.prod.js"></script><script src="/libs/quasar/quasar.umd.prod.js"></script>
            <script src="/libs/codemirror/codemirror.min.js"></script><script src="/js/MoquiLib.js"></script>
            <script src="/js/WebrootVue.qvt.js"></script><script src="/js/WebrootCode.js"></script><script>
            const app=Vue.createApp({data(){return {label:'Description (JSON)',content:'{}',buffer:'abc',bufferLabel:'Source',labelledby:undefined,showBuffer:true};}});
            app.use(Quasar);app.component('m-text-area',moqui.qvt.components['m-text-area']);app.component('m-code-editor',moqui.codeEditor.components['m-code-editor']);
            window.vm=app.mount('#app');window.mountFallback=()=>{
                const load=moqui.codeEditor.load;moqui.codeEditor.load=()=>Promise.reject(new Error('fixture bundle unavailable'));
                const fallbackApp=Vue.createApp({template:'<m-code-editor aria-label="Fallback source" name="fallbackSource" model-value="plain text"></m-code-editor>'});
                fallbackApp.use(Quasar);fallbackApp.component('m-code-editor',moqui.codeEditor.components['m-code-editor']);fallbackApp.mount('#fallback');moqui.codeEditor.load=load;
            };</script></body></html>`)
        page.waitFor(() => document.querySelectorAll('.cm-content').length === 3)
        assert.equal(page.locator('#field .cm-content[role="textbox"]').evaluate(el => el.getAttribute('aria-label')), 'Description (JSON)')
        assert.equal(page.locator('#field input[type="hidden"]').evaluate(el => el.name), 'description')
        assert.equal(page.locator('#unnamed .cm-content').evaluate(el => el.hasAttribute('aria-label') || el.hasAttribute('aria-labelledby')), false)
        page.evaluate(async () => {vm.label='Revised description';await Vue.nextTick();return true})
        assert.equal(page.locator('#field .cm-content').evaluate(el => el.getAttribute('aria-label')), 'Revised description')
        page.evaluate(async () => {
            vm.$refs.buffer.view.dispatch({changes:{from:3,insert:'!'}});await Vue.nextTick()
            vm.showBuffer=false;await Vue.nextTick();vm.bufferLabel='Restored source';vm.showBuffer=true;await Vue.nextTick();return true
        })
        page.waitFor(() => !!document.querySelector('#buffer .cm-content'))
        assert.equal(page.locator('#buffer .cm-content').evaluate(el => el.getAttribute('aria-label')), 'Restored source')
        assert.equal(page.evaluate(() => vm.$refs.buffer.view.state.doc.toString()), 'abc!')
        page.evaluate(async () => {vm.labelledby='buffer-heading';await Vue.nextTick();return true})
        assert.equal(page.locator('#buffer .cm-content').evaluate(el => el.getAttribute('aria-labelledby')), 'buffer-heading')
        page.evaluate(async () => {CodeMirror.undo(vm.$refs.buffer.view);await Vue.nextTick();return true})
        assert.equal(page.evaluate(() => vm.buffer), 'abc', 'naming updates preserve the retained undo history and model binding')
        page.evaluate(async () => {vm.bufferLabel=undefined;vm.labelledby=undefined;await Vue.nextTick();return true})
        assert.equal(page.locator('#buffer .cm-content').evaluate(el => el.hasAttribute('aria-label') || el.hasAttribute('aria-labelledby')), false)
        page.evaluate(() => {mountFallback();return true})
        page.waitFor(() => !!document.querySelector('#fallback textarea'))
        assert.deepEqual(page.locator('#fallback textarea').evaluate(el => ({label:el.getAttribute('aria-label'),name:el.name,value:el.value})),
            {label:'Fallback source',name:'fallbackSource',value:'plain text'})
    },
})

browser.runInPage({
    scripts: ["/js/MoquiLib.js", "/js/WebrootVue.qvt.js", "/libs/marked/marked.umd.min.js", "/libs/dompurify/purify.min.js"],
    test: "/files/component/webroot/test/client/pages/WebrootVue.qvt.markdown.page.js",
})

// moqui.mermaid.run (m-mermaid, an m-markdown fence, the Assist canvas) with what a diagram may load: each kind with an
// address of this site, which is shown, and with one of another host. The page's policy refuses what is not of this site
// before a request is made, and says so in an event with the address: none may come. All diagrams stay in the page and are waited for
// together, so an address of the other host has the diagram's name in it.
feature("a diagram shows this site's images and asks nothing of another host while it is drawn", {
    when() {
        const page = browser.newPage({settleAfterAction: false})
        page.allowProblems(/diagram|mermaid/i)
        page.setContent(`<!doctype html><html><head><script>
            window.asked = [];
            document.addEventListener("securitypolicyviolation", (event) => window.asked.push(event.blockedURI));</script>
            <meta http-equiv="Content-Security-Policy" content="img-src 'self' data: blob:; media-src 'self'; font-src 'self' data:; connect-src 'self'; frame-src 'none'; style-src 'self' 'unsafe-inline'">
            </head><body><script src="/js/MoquiLib.js"></script><script src="/js/WebrootVue.qvt.js"></script></body></html>`)
        page.evaluate(() => {
            const own = "/files/component/webroot/screen/webroot/images/pwa-icon-192.png"
            const far = "https://far.example/a.png"
            const named = (text, name) => text.replace(/far\.example\//g, `far.example/${name}/`)
            const kinds = {
                node: (at) => `flowchart LR\n  a@{ img: "${at}", label: "Picture", w: 60, h: 60, constraint: "on" } --> b`,
                nodeLines: (at) => `flowchart LR\n  a@{\n    label: 'Picture'\n    img: ${at}\n  }\n  a --> b`,
                label: (at) => `flowchart LR\n  a["<img src='${at}' alt='Picture' width='20' height='20'> words"] --> b`,
                edge: (at) => `flowchart LR\n  a -- "<img src='${at}' alt='Picture' width='20' height='20'> words" --> b`,
                participant: (at) => `sequenceDiagram\n  participant a\n  properties a: {"icon": "${at}"}\n  a->>b: hello`,
                style: (at) => `stateDiagram-v2\n  [*] --> a\n  classDef x background-image:url(${at}),color:#ff0000\n  class a x`,
                person: (at) => `C4Context\n  Person(a, "Words")\n  UpdateElementStyle(a, $bgColor="url(${at})", $borderColor="red")`,
            }
            // the same in the ways of writing an address that a text can hide it by; all of another host
            const hidden = {
                slashes: "flowchart LR\n  a@{ img: \"//far.example/a.png\", label: \"Picture\" } --> b",
                escapedKey: "flowchart LR\n  a@{ \"\\x69mg\": \"https://far.example/a.png\", label: \"Picture\" } --> b",
                escapedValue: "flowchart LR\n  a@{ img: \"\\x68ttps://far.example/a.png\", label: \"Picture\" } --> b",
                entity: "flowchart LR\n  a[\"<img src='https#58;//far.example/a.png' alt='Picture'> words\"] --> b",
                htmlEntity: "flowchart LR\n  a[\"<img src='&#104;ttps://far.example/a.png' alt='Picture'> words\"] --> b",
                markdown: "flowchart LR\n  a[\"`![Picture](https://far.example/a.png) <img src=https://far.example/a.png alt=Picture>`\"] --> b",
                labelStyle: "flowchart LR\n  a[\"<span style='background:url(https://far.example/a.png)'>words</span>\"] --> b",
                media: "flowchart LR\n  a[\"<video src='https://far.example/v.mp4' poster='https://far.example/a.png'></video><audio src='https://far.example/a.mp3'></audio>\"] --> b",
                svg: "flowchart LR\n  a[\"<svg width='9' height='9'><image href='https://far.example/a.png' width='9' height='9'></image></svg> words\"] --> b",
                styleEscape: "stateDiagram-v2\n  [*] --> a\n  classDef x background-image:u\\72l(https://far.example/a.png),color:#ff0000\n  class a x",
                styleEntity: "stateDiagram-v2\n  [*] --> a\n  classDef x background-image:#117;rl(https://far.example/a.png),color:#ff0000\n  class a x",
                generic: "classDiagram\n  class A {\n    +List~img src=https://far.example/a.png~ x\n  }",
                theme: "%%{init: {\"themeCSS\": \".node { background: url(https://far.example/a.png) }\"}}%%\nflowchart LR\n  a --> b",
                font: "%%{init: {\"fontFamily\": \"x; background: url(https://far.example/a.png)\"}}%%\nflowchart LR\n  a --> b",
                quoted: "stateDiagram-v2\n  [*] --> a\n  classDef x background-image:url(\"https://far.example/a)b.png\"),color:#ff0000\n  class a x",
                quotedSingle: "stateDiagram-v2\n  [*] --> a\n  classDef x background-image:url('https://far.example/a)b.png'),color:#ff0000\n  class a x",
                imageSet: "stateDiagram-v2\n  [*] --> a\n  classDef x background-image:image-set(\"https://far.example/a)b.png\" 1x),color:#ff0000\n  class a x",
                imageSetSingle: "stateDiagram-v2\n  [*] --> a\n  classDef x background-image:-webkit-image-set('https://far.example/a)b.png' 1x),color:#ff0000\n  class a x",
                notClosed: "stateDiagram-v2\n  [*] --> a\n  classDef x background-image:url(\"https://far.example/a.png\n  class a x",
                own: `stateDiagram-v2\n  [*] --> a\n  classDef x background-image:url(${own}),color:#ff0000\n  class a x`,
                semicolon: "stateDiagram-v2\n  [*] --> a\n  classDef x color:#ff0000,background-image:u;rl(https://far.example/a.png)\n  class a x",
                directive: "stateDiagram-v2\n  [*] --> a\n  classDef x background-image:u%%{wrap}%%rl(https://far.example/a.png)\n  class a x",
                nodeEntity: "flowchart LR\n  a@{ img: \"https#58;//far.example/a.png\", label: \"Picture\" } --> b",
                nodeMarks: "flowchart LR\n  a@{ img: \"https\uFB02\u00B0\u00B058\u00B6\u00DF//far.example/a.png\", label: \"Picture\" } --> b",
                front: "---\nconfig:\n  themeVariables:\n    xyChart:\n      backgroundColor: \"url(https://far.example/a.png)\"\n---\nxychart-beta\n  x-axis [a, b]\n  bar [1, 2]",
                purify: "%%{init: {\"dompurifyConfig\": {\"FORBID_TAGS\": []}}}%%\nflowchart LR\n  a[\"<img src='https://far.example/a.png'> words\"] --> b",
            }
            // diagrams with nothing to load, some with words that look like it
            const plain = {
                front: "\n---\ntitle: Orders\nconfig:\n  theme: forest\n---\nflowchart LR\n  a --> b",
                theme: "%%{init: {\"theme\": \"base\", \"themeVariables\": {\"primaryColor\": \"#ffcc00\"}}}%%\nflowchart LR\n  a --> b",
                click: "flowchart LR\n  a --> b\n  click a \"https://far.example/page\" \"Open\"",
                address: "flowchart LR\n  a[\"see https://far.example/page?x=1 or upload image(s)\"] --> b\n  style a fill:#f9f,stroke:#333;",
                fragment: "stateDiagram-v2\n  [*] --> a\n  classDef x fill:url(#shade),color:#ff0000\n  class a x",
                fragmentQuoted: "%%{init: {\"themeCSS\": \".node rect { filter: url('#shade'); }\"}}%%\nflowchart LR\n  a --> b",
                methods: "classDiagram\n  class A {\n    +url()\n    +image(String name)\n  }",
                icon: "flowchart LR\n  a[\"fa:fa-truck Ship\"] --> b",
                math: "flowchart LR\n  a[\"$$\\frac{1}{2}$$\"] --> b",
            }
            const draw = async (text) => {
                const node = document.createElement("pre")
                node.textContent = text
                document.body.appendChild(node)
                await moqui.mermaid.run([node], { theme: "default" }).catch(() => null)
                const images = Array.from(node.querySelectorAll("img, image")).map((el) => el.getAttribute("src") || el.getAttribute("href") || el.getAttribute("xlink:href"))
                return { drawn: !!node.querySelector("svg"), images,
                    css: /url\([^)]*(far\.example|pwa-icon)/.test(node.innerHTML), words: Array.from(node.querySelectorAll("foreignObject"), (el) => el.textContent).join(" ") || node.textContent.trim() }
            }
            ;(async () => {
                const out = { own: {}, far: {}, hidden: {}, plain: {} }
                for (const [name, text] of Object.entries(kinds)) { out.own[name] = await draw(text(own)); out.far[name] = await draw(named(text(far), "far-" + name)) }
                for (const [name, text] of Object.entries(hidden)) out.hidden[name] = await draw(named(text, "hidden-" + name))
                for (const [name, text] of Object.entries(plain)) out.plain[name] = await draw(named(text, "plain-" + name))
                // an address in CSS is asked for as the page is drawn, one frame after the diagram is there
                await new Promise((done) => setTimeout(done, 100))
                out.asked = window.asked.splice(0)
                // the policy does tell: a picture of another host the page itself shows
                const image = new Image()
                image.src = far
                await new Promise((done) => setTimeout(done, 100))
                out.told = window.asked
                window.out = out
            })()
        })
        const out = page.waitFor(() => window.out)
        page.close()
        return out
    },
    then({ own, far, hidden, plain, asked, told }) {
        asked.join() == "" && told.join() == "https://far.example/a.png"
        // a picture of this site is shown, one of another left out with its words kept; an address in CSS leaves the text as it is
        const names = (of, test) => Object.keys(of).filter((name) => test(of[name])).join()
        names(own, (one) => one.drawn && one.images.length && one.images.every((src) => src.endsWith("pwa-icon-192.png"))) == "edge,label,node,nodeLines,participant"
        names(far, (one) => one.drawn && !one.images.length) == "edge,label,node,nodeLines,participant"
        far.node.words.includes("Picture") && far.label.words.includes("[Picture] words") && far.edge.words.includes("[Picture] words")
        names(own, (one) => !one.drawn) == "person,style" && names(far, (one) => !one.drawn) == "person,style"
        names(hidden, (one) => one.drawn) == "entity,generic,htmlEntity,markdown,media,purify,slashes,svg"
        names(plain, (one) => !one.drawn) == ""
        hidden.theme.words.startsWith("%%{init:")
    },
})

// From WebrootCode.spec.js, merged here to share a spec run.
// The code editor's helpers and the vendored CodeMirror bundle, in the page. Was js/WebrootCode.test.js.

browser.runInPage({
    scripts: ["/js/MoquiLib.js", "/libs/codemirror/codemirror.min.js", "/libs/codemirror/legacy-modes.min.js",
        "/libs/codemirror/vim.min.js", "/libs/yjs/yjs.min.js", "/libs/codemirror/y-codemirror.min.js", "/js/WebrootCode.js"],
    test: "/files/component/webroot/test/client/pages/WebrootCode.page.js",
})

// Tools' SQL screen (component://tools/screen/Tools/Sql.qvue) mounted in the page with its transitions answered by fixtures
// shaped like org.moqui.dev.DatabaseServices' answers: a statement at the cursor with a :name parameter, its result in the
// grid and Fetch more, a run with changes through classify#Sql's confirmation and the typed database name, and an
// explain's plan with its marks. The services themselves are tested in crates/moqui-tools.
feature("the SQL screen runs a statement, fetches more, confirms changes and shows a plan", {
    expect() {
        const page = browser.newPage({settleAfterAction: false})
        page.setContent(`<!doctype html><html><head><link rel="stylesheet" href="/libs/quasar/quasar.prod.css"></head><body><div id="app"></div>
            <script src="/libs/vue/vue.global.prod.js"></script><script src="/libs/quasar/quasar.umd.prod.js"></script>
            <script src="/libs/codemirror/codemirror.min.js"></script><script src="/js/MoquiLib.js"></script>
            <script src="/js/WebrootVue.qvt.js"></script><script src="/js/WebrootCode.js"></script><script>
            const plan = JSON.stringify([{Plan: {"Node Type": "Hash Join", "Hash Batches": 4, "Plan Rows": 100, Plans: [
                {"Node Type": "Seq Scan", "Relation Name": "enumeration", "Plan Rows": 50000}]}}])
            const answers = {
                sqlInfo: () => ({db: "group:transactional", backend: "postgres", canRun: true, databases: [{value: "group:transactional", label: "transactional (postgres)"},
                    {value: "group:content", label: "content (postgres)"}]}),
                catalog: () => ({dialect: "postgres", tables: {enumeration: ["enum_id", "description"]}, entities: {"moqui.basic.Enumeration": "enumeration"}}),
                run: (p) => p.sqlText == "select fail" ? {errors: "relation fail does not exist"} : p.offset ? {results: [{seq: 1, sql: p.sqlText, givesRows: true, columns: ["a", "b"], records: [[3, "z"]], limitReached: false, rerunnable: true}]}
                    : p.allowChanges ? {results: [{seq: 1, sql: "select 1", givesRows: true, columns: ["x"], records: [[1]]}, {seq: 2, sql: "update t set x = 1", givesRows: false, rowsAffected: 3}]}
                    : {results: [{seq: 1, sql: p.sqlText, givesRows: true, columns: ["a", "b"], records: [[1, null], [2, "x"]], limitReached: true, rerunnable: true}]},
                classify: (p) => /update/.test(p.sqlText) ? {statements: [{sql: "select 1", changes: false}, {sql: "update t set x = 1", changes: true}],
                    changeCount: 1, token: "T1", confirmDatabaseName: "moqui", implicitCommit: false}
                    : {statements: [{sql: p.sqlText, changes: false}], changeCount: 0, token: "T2", confirmDatabaseName: "moqui"},
                explain: () => ({format: "json", plan, analyzed: false, relationRows: {enumeration: 50000}})
            }
            window.calls = []
            moqui.request = (url, options) => {
                const name = url.split("/").pop(), params = Object.assign({}, options && options.params)
                calls.push({name, method: (options && options.method) || "GET", params})
                return Promise.resolve({ok: true, status: 200, json: answers[name] ? answers[name](params) : {}})
            }
            window.notified = []
            moqui.notifyMessages = (messages, errors) => { notified.push(errors || messages) }
            moqui.handleAjaxError = (err) => { notified.push(String(err)) }
            fetch("/files/component/tools/screen/Tools/Sql.qvue").then((r) => r.text()).then((text) => {
                const module = {}
                // the script and template of the component file, cut by index: a closing script tag would end this script
                const part = (tag) => text.slice(text.indexOf("<" + tag + ">") + tag.length + 2, text.lastIndexOf("<" + "/" + tag + ">"))
                new Function("module", part("script"))(module)
                const component = Object.assign(module.exports, {template: part("template")})
                const app = Vue.createApp({data() { return {basePath: "/apps", linkBasePath: "/qapps", currentPathList: ["tools", "Sql"]} },
                    template: '<sql-screen ref="screen"></sql-screen>'})
                app.use(Quasar)
                app.component("sql-screen", component)
                app.component("m-code-editor", moqui.codeEditor.components["m-code-editor"])
                window.vm = app.mount("#app")
            })
            </script></body></html>`)
        page.waitFor(() => !!(window.vm && vm.$refs.screen && vm.$refs.screen.databases.length === 2 && vm.$refs.screen.schema && window.Tabulator && moqui.sql))
        assert.equal(page.evaluate(() => vm.$refs.screen.editorLanguage), "sql:postgres")
        assert.deepEqual(page.evaluate(() => JSON.parse(JSON.stringify(vm.$refs.screen.tableEntities))), {enumeration: ["moqui.basic.Enumeration"]})
        // the statement at the cursor, its :id parameter bound by name
        page.evaluate(async () => { const s = vm.$refs.screen; s.sqlText = "select :id as a, b from enumeration;\nupdate t set x = 1"; s.cursor = 3
            s.parameterValues.id = "A1"; await Vue.nextTick(); s.view = null; s.run("statement"); return true })
        page.waitFor(() => document.querySelectorAll("#app .tabulator-row").length === 2)
        const run = page.evaluate(() => JSON.parse(JSON.stringify(calls.filter((call) => call.name === "run")[0])))
        assert.equal(run.method, "POST")
        assert.equal(run.params.sqlText, "select :id as a, b from enumeration")
        assert.equal(run.params.parametersJson, JSON.stringify({id: "A1"}))
        assert.equal(run.params.db, "group:transactional")
        assert.ok(!run.params.allowChanges && !run.params.token, "read only unless Allow changes")
        assert.equal(page.evaluate(() => document.querySelector("#app .tabulator-cell.m-grid-null").textContent), "null")
        // Fetch more: the same statement from the rows the grid has
        page.evaluate(() => { const s = vm.$refs.screen; s.fetchMore(s.current); return true })
        page.waitFor(() => document.querySelectorAll("#app .tabulator-row").length === 3)
        assert.equal(page.evaluate(() => calls.filter((call) => call.name === "run")[1].params.offset), 2)
        // Allow changes: classify, the confirmation waits for the typed name, then the run with its token
        page.evaluate(async () => { const s = vm.$refs.screen; s.allowChanges = true; s.run("script"); return true })
        page.waitFor(() => vm.$refs.screen.confirmOpen === true)
        assert.equal(page.evaluate(() => calls.filter((call) => call.name === "run").length), 2, "nothing runs before the confirmation")
        assert.deepEqual(page.evaluate(() => JSON.parse(JSON.stringify(vm.$refs.screen.confirm.statements.map((statement) => statement.sql)))), ["update t set x = 1"])
        page.evaluate(async () => { const s = vm.$refs.screen; s.typedName = "moqui"; s.confirmed(); return true })
        page.waitFor(() => vm.$refs.screen.lines.length === 1)
        const changed = page.evaluate(() => JSON.parse(JSON.stringify(calls.filter((call) => call.name === "run")[2].params)))
        assert.equal(changed.allowChanges, true)
        assert.equal(changed.token, "T1")
        assert.equal(changed.confirmDatabaseName, "moqui")
        assert.equal(page.evaluate(() => vm.$refs.screen.lines[0].text), "Statement 2: 3 rows changed")
        // Explain: the plan tree with its marks
        page.evaluate(() => { const s = vm.$refs.screen; s.cursor = 3; s.explain(false); return true })
        page.waitFor(() => vm.$refs.screen.planOpen === true && document.body.textContent.includes("Seq scan over 10k rows"))
        assert.ok(page.evaluate(() => document.body.textContent.includes("Spilled to disk")))
        assert.equal(page.evaluate(() => JSON.stringify(notified)), "[]")
        // Allow changes on, nothing that changes data: run read only, no confirmation, no token
        page.evaluate(async () => { const s = vm.$refs.screen; s.planOpen = false; s.sqlText = "select 9"; s.cursor = 1; s.run("statement"); return true })
        page.waitFor(() => calls.filter((call) => call.name === "run").length === 4)
        const readOnly = page.evaluate(() => JSON.parse(JSON.stringify(calls.filter((call) => call.name === "run")[3].params)))
        assert.ok(!readOnly.allowChanges && !readOnly.token, "nothing to confirm")
        assert.equal(page.evaluate(() => vm.$refs.screen.confirmOpen), false)
        // a run that fails leaves no results of the run before it
        page.evaluate(async () => { const s = vm.$refs.screen; s.allowChanges = false; s.sqlText = "select fail"; s.cursor = 1; s.run("statement"); return true })
        page.waitFor(() => vm.$refs.screen.results.length === 0 && notified.length === 1)
        assert.equal(page.evaluate(() => notified[0]), "relation fail does not exist")
    },
})

// Tools' data grid (component://tools/screen/Tools/Data/Grid.qvue) mounted in the page on the vendored Tabulator, its
// transitions answered by fixtures shaped like org.moqui.dev.DatabaseServices' data grid answers: the rows, an edit, a
// save with a refused row marked and its edits kept, a pasted range, undo, and an export sent as a download.
feature("the data grid loads rows, edits, saves with a refused row, pastes a range, undoes and exports", {
    expect() {
        const page = browser.newPage({settleAfterAction: false})
        page.setContent(`<!doctype html><html><head><link rel="stylesheet" href="/libs/quasar/quasar.prod.css"></head><body><div id="app"></div>
            <script src="/libs/vue/vue.global.prod.js"></script><script src="/libs/quasar/quasar.umd.prod.js"></script>
            <script src="/js/MoquiLib.js"></script><script src="/js/MoquiL10n.js"></script><script>
            const columns = [{name: "thingId", title: "Thing", type: "text", editable: false, editor: null, pk: true, notNull: true, maxLength: 20},
                {name: "description", title: "Description", type: "text", editable: true, editor: "input", pk: false, notNull: false, maxLength: 40},
                {name: "amount", title: "Amount", type: "number", editable: true, editor: "number", pk: false},
                {name: "created", title: "Created", type: "date-time", editable: true, editor: "datetime"}]
            const rows = [{thingId: "T1", description: "One", amount: 1, created: "1735689600000", _stamp: "s1"}, {thingId: "T2", description: "Two", amount: 2, _stamp: "s2"},
                {thingId: "T3", description: "Three", amount: null, _stamp: "s3"}]
            let saves = 0
            // a SQL result's columns: its labels, each with the entity field it saves to
            const sqlColumns = [{name: "enum_id", title: "enum_id", type: "text", editable: false, editor: null, pk: true, field: "enumId"},
                {name: "description", title: "description", type: "text", editable: true, editor: "input", pk: false, field: "description"}]
            const answers = {
                gridInfo: () => ({entityNames: [], userId: "U1", canSql: false, related: null}),
                gridColumns: (p) => JSON.parse(p.sourceJson).type == "sql" ? {columns: sqlColumns, entityName: "moqui.basic.Enumeration", hasStamp: true,
                    keyColumns: ["enum_id"], stampColumn: "last_updated_stamp"} : {columns, entityName: "moqui.test.Thing", hasStamp: true},
                gridRows: (p) => JSON.parse(p.sourceJson).type == "sql" ? {last_page: 1, data: [{enum_id: "E1", description: "First", _stamp: "e1"}]}
                    : {last_page: 1, last_row: 3, data: JSON.parse(JSON.stringify(rows))},
                gridSave: () => ++saves == 1 ? {saved: false, refused: [{kind: "update", index: 0, pk: {thingId: "T1"}, message: "Description is too long",
                    fieldErrors: {description: "too long"}, conflict: false}]} : {saved: true, updated: 2, created: 0, deleted: 0, createdKeys: []},
                gridExport: () => ({location: "runtime://tmp/grid-export/U1/abc/Thing.csv", fileName: "Thing.csv", contentType: "text/csv", rowCount: 3})
            }
            window.calls = []
            moqui.request = (url, options) => {
                const name = url.split("/").pop(), params = Object.assign({}, options && options.params)
                calls.push({name, method: (options && options.method) || "GET", params})
                return Promise.resolve({ok: true, status: 200, json: answers[name] ? answers[name](params) : {}})
            }
            window.notified = []
            moqui.notifyMessages = (messages, errors) => { notified.push(errors || messages) }
            moqui.handleAjaxError = (err) => { notified.push(String(err)) }
            window.downloads = []
            HTMLAnchorElement.prototype.click = function () { downloads.push(this.getAttribute("href")) }
            fetch("/files/component/tools/screen/Tools/Data/Grid.qvue").then((r) => r.text()).then((text) => {
                const module = {}
                const part = (tag) => text.slice(text.indexOf("<" + tag + ">") + tag.length + 2, text.lastIndexOf("<" + "/" + tag + ">"))
                new Function("module", part("script"))(module)
                const component = Object.assign(module.exports, {template: part("template")})
                const app = Vue.createApp({data() { return {basePath: "/apps", linkBasePath: "/qapps", currentPathList: ["tools", "Data", "Grid"],
                    currentParameters: {entityName: "moqui.test.Thing"}} }, template: '<grid-screen ref="grid"></grid-screen>'})
                app.use(Quasar)
                app.component("grid-screen", component)
                window.vm = app.mount("#app")
            })
            </script></body></html>`)
        page.waitFor(() => !!(window.vm && vm.$refs.grid && vm.$refs.grid.ready && document.querySelectorAll("#app .tabulator-row").length === 3))
        assert.ok(page.evaluate(() => !!document.querySelector("#app .m-data-grid.tabulator")), "the grid has the theme's class")
        const dates = page.evaluate(() => {
            const grid = vm.$refs.grid.grid
            const cell = grid.getRows()[0].getCell("created"), raw = cell.getValue()
            const display = cell.getElement().textContent === moqui.l10n.formatTimestamp(Number(raw))
            cell.edit(true)
            cell.getElement().querySelector("input").blur()
            const format = (field, value) => grid.getColumn(field).getDefinition().formatter({
                getValue: () => value, getElement: () => document.createElement("div")
            }).textContent
            return {display, unchanged: cell.getValue() === raw, undo: grid.getHistoryUndoSize(),
                empty: format("created", null), text: format("description", "00123")}
        })
        assert.deepEqual(dates, {display: true, unchanged: true, undo: 0, empty: "null", text: "00123"})
        const rowsCall = page.evaluate(() => JSON.parse(JSON.stringify(calls.find((call) => call.name === "gridRows"))))
        assert.equal(JSON.parse(rowsCall.params.sourceJson).entityName, "moqui.test.Thing")
        assert.equal(rowsCall.params.page, 1)
        assert.equal(page.evaluate(() => document.querySelector("#app .tabulator-row:nth-child(3) .tabulator-cell[tabulator-field=amount]").textContent), "null")
        // an edit: marked, counted
        page.evaluate(() => { vm.$refs.grid.grid.getRows()[0].getCell("description").setValue("Changed"); return true })
        page.waitFor(() => vm.$refs.grid.changeCount === 1)
        assert.ok(page.evaluate(() => document.querySelector("#app .tabulator-row .tabulator-cell[tabulator-field=description]").classList.contains("m-grid-edited")))
        // a save the server refuses: the row and its cell are marked, the edit is kept
        page.evaluate(() => { vm.$refs.grid.save(); return true })
        page.waitFor(() => !!document.querySelector("#app .tabulator-row.m-grid-refused"))
        const saveCall = page.evaluate(() => JSON.parse(JSON.stringify(calls.filter((call) => call.name === "gridSave")[0])))
        assert.equal(saveCall.method, "POST", "a save is a POST")
        const saved = saveCall.params
        assert.deepEqual(JSON.parse(saved.updatesJson), [{pk: {thingId: "T1"}, stamp: "s1", fields: {description: "Changed"}}], "only the edited field, with the stamp")
        assert.equal(page.evaluate(() => document.querySelector("#app .tabulator-row.m-grid-refused .tabulator-cell[tabulator-field=description]").title), "too long")
        assert.equal(page.evaluate(() => vm.$refs.grid.changeCount), 1, "the edit is kept")
        // with changes unsaved, the header's sort and filters wait
        assert.ok(page.evaluate(() => document.querySelector("#app .m-data-grid").classList.contains("m-grid-locked")))
        // a pasted range: two cells of the description column, pasted into from the clipboard module as the browser's paste
        // event reaches it (a synthetic paste event carries no data)
        page.evaluate(() => {
            const grid = vm.$refs.grid.grid, rows = grid.getRows()
            grid.addRange(rows[1].getCell("description"), rows[2].getCell("description"))
            return true
        })
        page.evaluate(() => {
            const grid = vm.$refs.grid.grid
            grid.modules.clipboard.paste({target: grid.element.querySelector(".tabulator-tableholder"), clipboardData: {getData: () => "Pasted A\nPasted B"}, preventDefault() {}})
            return true
        })
        assert.equal(page.evaluate(() => JSON.stringify(vm.$refs.grid.grid.getRanges()[0].getCells().flat().map((cell) => cell.getValue()))), JSON.stringify(["Pasted A", "Pasted B"]))
        page.waitFor(() => vm.$refs.grid.changeCount === 3)
        // undo takes the whole paste back in one step
        page.evaluate(() => { vm.$refs.grid.undo(); return true })
        page.waitFor(() => JSON.stringify(vm.$refs.grid.grid.getRanges()[0].getCells().flat().map((cell) => cell.getValue())) === JSON.stringify(["Two", "Three"]))
        assert.equal(page.evaluate(() => vm.$refs.grid.changeCount), 1, "the edit before the paste stays")
        // the save goes through: the edits are cleared and the rows read again
        page.evaluate(() => { vm.$refs.grid.save(); return true })
        page.waitFor(() => vm.$refs.grid.changeCount === 0 && calls.filter((call) => call.name === "gridRows").length >= 2)
        // export: the file written by the server, sent as a download of the user's own place
        page.evaluate(() => { vm.$refs.grid.exportRows("csv"); return true })
        page.waitFor(() => downloads.length === 1)
        const download = page.evaluate(() => downloads[0])
        assert.ok(download.includes("/gridDownload?location=" + encodeURIComponent("runtime://tmp/grid-export/U1/abc/Thing.csv")), download)
        assert.ok(download.includes("contentType=text%2Fcsv"), download)
        // a SQL result saves to its entity: each label sent as the entity field it is
        page.evaluate(() => { vm.$refs.grid.open({type: "sql", db: "group:transactional", sql: "select enum_id, description from enumeration"}); return true })
        page.waitFor(() => vm.$refs.grid.ready && vm.$refs.grid.grid.getRows().length === 1 && vm.$refs.grid.grid.getRows()[0].getData().enum_id === "E1")
        page.evaluate(() => { vm.$refs.grid.grid.getRows()[0].getCell("description").setValue("Edited"); return true })
        page.waitFor(() => vm.$refs.grid.changeCount === 1)
        page.evaluate(() => { vm.$refs.grid.save(); return true })
        page.waitFor(() => calls.filter((call) => call.name === "gridSave").length === 3)
        const sqlSave = page.evaluate(() => JSON.parse(JSON.stringify(calls.filter((call) => call.name === "gridSave")[2])))
        assert.equal(sqlSave.method, "POST")
        assert.equal(sqlSave.params.saveEntityName, "moqui.basic.Enumeration")
        assert.deepEqual(JSON.parse(sqlSave.params.updatesJson), [{pk: {enumId: "E1"}, stamp: "e1", fields: {description: "Edited"}}])
        const sqlRows = page.evaluate(() => JSON.parse(JSON.stringify(calls.filter((call) => call.name === "gridRows").pop())))
        assert.equal(sqlRows.method, "POST", "a SQL source is read in a POST body")
        assert.equal(JSON.parse(sqlRows.params.sourceJson).keyColumns[0], "enum_id")
    },
})

// The SQL editor's helpers (js/WebrootSql.js), in the page.

browser.runInPage({
    scripts: ["/js/MoquiLib.js", "/js/WebrootSql.js"],
    test: "/files/component/webroot/test/client/pages/WebrootSql.page.js",
})

// From WebrootVue.qvt.code.spec.js, merged here to share a spec run.
// m-code on the vendored highlight.js, in the page. Was js/WebrootVue.qvt.code.test.js.

browser.runInPage({
    scripts: ["/js/MoquiLib.js", "/js/WebrootVue.qvt.js", "/libs/highlightjs/highlight.min.js"],
    test: "/files/component/webroot/test/client/pages/WebrootVue.qvt.code.page.js",
})

// moqui-highlight.js, the html pages' highlighter on the same helpers (moqui.code of MoquiLib.js) and library, in the page.

browser.runInPage({
    scripts: ["/js/MoquiLib.js", "/libs/highlightjs/highlight.min.js", "/js/moqui-highlight.js"],
    test: "/files/component/webroot/test/client/pages/moqui-highlight.page.js",
})

// From WebrootVue.qvt.coedit.spec.js, merged here to share a spec run.
// m-coedit's provider on the vendored Tiptap bundle (with Yjs, its own library, loaded first), in the page. Was
// js/WebrootVue.qvt.coedit.test.js.

browser.runInPage({
    scripts: ["/libs/vue/vue.global.prod.js", "/libs/quasar/quasar.umd.prod.js", "/libs/yjs/yjs.min.js", "/libs/tiptap/tiptap.min.js", "/js/MoquiLib.js", "/js/WebrootVue.qvt.js"],
    test: "/files/component/webroot/test/client/pages/WebrootVue.qvt.coedit.page.js",
})

