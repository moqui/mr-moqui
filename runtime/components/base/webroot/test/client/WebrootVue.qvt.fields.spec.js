// The qvt field components with Quasar, in the page: what a field's own props check before its form submits.
// WebrootVue.qvt.js starts the Vue app only when the page has #moqui-config plus Vue and Quasar. This page has none of those.
spec({ server: false, timeout: 60 })

// BOSS PR-UI-042: required on a drop-down reached its search input, which is empty once an option is chosen, so the
// browser refused a completed form. Required now checks the selected value.
feature("a required drop-down refuses an empty choice and submits a chosen one", {
    expect() {
        const page = browser.newPage()
        page.setContent(`<!doctype html><html><head><link rel="stylesheet" href="/libs/quasar/quasar.prod.css"></head><body><div id="app">
            <m-form action="/staff" :fields-initial="{projectId:''}" v-slot="form">
                <m-drop-down id="staff-project" name="projectId" label="Project" required required-manual-select v-model="form.fields.projectId"
                    :options="[{value:'SUPP',label:'Support'},{value:'IRON',label:'IronStone'}]"></m-drop-down>
                <q-btn id="staff-submit" type="submit" label="Request"></q-btn>
            </m-form>
            </div><script src="/libs/vue/vue.global.prod.js"></script><script src="/libs/quasar/quasar.umd.prod.js"></script>
            <script src="/js/MoquiLib.js"></script><script src="/js/WebrootVue.qvt.js"></script><script>
            window.requests=[];
            const realFetch=window.fetch;window.fetch=async(url,init)=>{
                if(String(url)==='/staff'){requests.push(Object.fromEntries(init.body.entries()));return new Response(JSON.stringify({messageInfos:['Requested']}),{status:200});}
                return realFetch(url,init);
            };
            const app=Vue.createApp({data(){return {appRootPath:'',moquiSessionToken:'fixture-token',loading:0};},
                methods:{getCsrfToken(){},addNotify(){}}});
            app.use(Quasar,{plugins:moqui.qvt.quasarPlugins(Quasar)});app.config.globalProperties.moqui=moqui;
            ['m-form','m-drop-down'].forEach(name=>app.component(name,moqui.qvt.components[name]));
            window.vm=moqui.webrootVue=app.mount('#app');
            </script></body></html>`)
        page.waitFor(() => window.vm && document.querySelector('#staff-submit'))
        assert.equal(page.evaluate(() => document.querySelectorAll('#app input[required]').length), 0, 'no native required on the search input')
        page.locator('#staff-submit').click()
        page.waitFor(() => document.body.textContent.includes('Please select an option'))
        assert.equal(page.evaluate(() => requests.length), 0, 'an empty choice is refused')
        page.locator('#staff-project').click()
        page.locator('.q-menu').getByText('Support', {exact: true}).click()
        page.locator('#staff-submit').click()
        page.waitFor(() => requests.length === 1)
        assert.equal(page.evaluate(() => requests[0].projectId), 'SUPP')
    },
})

// F1 (plans/MR-Upgrade-Framework.md): under compact density a form-single field that only shows a value (compact-text, which the macros
// write in an m-field-ro box) is its label and value as text (a dt and a dd, no field box), an id in the mono font and a number right aligned, and a run of them flows into columns; a field with an
// input keeps its box and its row. Comfortable draws the read-only box again, at once.
feature("compact density draws a field that only shows a value as label and value text, in columns", {
    expect() {
        const page = browser.newPage({ viewport: { width: 1440, height: 900 } })
        page.setContent(`<!doctype html><html><head><link rel="stylesheet" href="/libs/quasar/quasar.prod.css"><link rel="stylesheet" href="/css/WebrootVue.qvt.css"></head>
            <body><div id="app" style="width:1100px">
            <m-form id="OrderHeader" action="/update" :fields-initial="{orderId:'SO100',orderId_display:'SO100',grandTotal:'56.5',placedBy:'Joe',note:''}" v-slot="formProps">
                <div class="q-ma-sm m-field-ro"><m-display name="orderId" id="OrderHeader_orderId_display" label="Order" label-wrapper compact-text class="String m-id" v-model="formProps.fields.orderId" :display="formProps.fields.orderId_display" :fields="formProps.fields"></m-display></div>
                <div class="q-ma-sm m-field-ro"><m-display name="grandTotal" id="OrderHeader_grandTotal_display" label="Total" label-wrapper compact-text class="BigDecimal" v-model="formProps.fields.grandTotal" :fields="formProps.fields"></m-display></div>
                <div class="q-ma-sm m-field-ro"><m-field label="Placed by" compact-text><a href="/party" id="placedBy">Joe</a></m-field></div>
                <div class="big-row-item"><m-display name="status" id="OrderHeader_status_display" label="Status" label-wrapper :display="'Approved'"></m-display></div>
                <div class="q-ma-sm"><m-text-line id="OrderHeader_note" name="note" label="Note" v-model="formProps.fields.note" :fields="formProps.fields"></m-text-line></div>
            </m-form>
            </div><script src="/libs/vue/vue.global.prod.js"></script><script src="/libs/quasar/quasar.umd.prod.js"></script>
            <script src="/js/MoquiLib.js"></script><script src="/js/WebrootVue.qvt.js"></script><script>
            const app=Vue.createApp({data(){return {appRootPath:'',moquiSessionToken:'fixture-token',loading:0};},methods:{getCsrfToken(){},addNotify(){}}});
            app.use(Quasar,{plugins:moqui.qvt.quasarPlugins(Quasar)});app.config.globalProperties.moqui=moqui;
            ['m-form','m-display','m-field','m-text-line'].forEach(name=>app.component(name,moqui.qvt.components[name]));
            moqui.applyDensity('compact');
            window.vm=moqui.webrootVue=app.mount('#app');
            </script></body></html>`)
        page.waitFor(() => !!(window.vm && document.querySelector('#OrderHeader_orderId_display')))
        const compact = page.evaluate(() => {
            const order = document.getElementById('OrderHeader_orderId_display')
            const total = document.getElementById('OrderHeader_grandTotal_display')
            const boxes = Array.from(document.querySelectorAll('.m-field-ro'))
            const note = document.getElementById('OrderHeader_note').closest('.q-ma-sm')
            return {
                tag: order.tagName, label: order.previousElementSibling.textContent, labelId: order.previousElementSibling.id, value: order.textContent,
                boxes: document.querySelectorAll('.m-field-ro .q-field').length, mono: getComputedStyle(order).fontFamily.indexOf('Mono') >= 0,
                align: getComputedStyle(total).textAlign, linkLabel: document.getElementById('placedBy').closest('dd').previousElementSibling.textContent,
                fieldset: getComputedStyle(document.querySelector('#app fieldset')).display,
                tops: boxes.map((box) => Math.round(box.getBoundingClientRect().top)), heights: boxes.map((box) => Math.round(box.getBoundingClientRect().height)),
                noteWidth: Math.round(note.getBoundingClientRect().width), noteBox: !!note.querySelector('.q-field'),
                bigBox: !!document.querySelector('.big-row-item .q-field') && !document.querySelector('.big-row-item dl')
            }
        })
        assert.equal(compact.tag, 'DD')
        assert.deepEqual([compact.label, compact.labelId, compact.value], ['Order', 'OrderHeader_orderId_display_label', 'SO100'])
        assert.equal(compact.boxes, 0, 'no field box around a value that is only shown')
        assert.ok(compact.mono, 'an id in the mono font')
        assert.equal(compact.align, 'right', 'a number right aligned')
        assert.equal(compact.linkLabel, 'Placed by')
        assert.equal(compact.fieldset, 'grid')
        // three columns on one line at 1100 px, each a line of text; the input keeps its box on a row of its own
        assert.equal(new Set(compact.tops).size, 1, JSON.stringify(compact.tops))
        assert.ok(compact.heights.every((height) => height < 28), JSON.stringify(compact.heights))
        assert.ok(compact.noteBox && compact.noteWidth > 1000, JSON.stringify(compact))
        // a display the macros did not mark compact-text (a field-row-big's, or one beside a button) keeps its box
        assert.ok(compact.bigBox, 'a field-row-big display keeps its box')
        page.evaluate(() => { moqui.applyDensity('comfortable'); return true })
        page.waitFor(() => document.querySelectorAll('.m-field-ro .q-field').length === 3)
        assert.equal(page.evaluate(() => document.querySelectorAll('#app dl.m-field-text').length), 0)
    },
})
