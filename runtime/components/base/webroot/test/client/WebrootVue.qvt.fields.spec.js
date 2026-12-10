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

// Round 2 browser check (plans/MR-Upgrade-Framework.md): under compact a form-single's field drew its value outside its box (a
// drop-down's chosen option under it) or over its label (a text, a date), and a narrow field cut its label. Each value is inside its
// box and under its label, the label whole; a list row editor's field without a label is 32 px with its value inside (a narrow
// drop-down's long option cut on its line, not pushing its search input to a second). A list's row
// is one line: a long text is clipped with an ellipsis and shows whole on hover (on a touch screen, on a tap), a number and a
// cell of buttons keep their width, a cell of stacked blocks keeps them stacked, and a field styled m-wrap wraps.
feature("compact fields keep their value inside the box under the label, and a list row is one line", {
    expect() {
        const page = browser.newPage({ viewport: { width: 1440, height: 900 } })
        page.setContent(`<!doctype html><html><head><link rel="stylesheet" href="/libs/quasar/quasar.prod.css"><link rel="stylesheet" href="/css/WebrootVue.qvt.css"></head>
            <body><div id="app" style="width:1100px">
            <m-form id="EditInvoice" action="/update" :fields-initial="{description:'Office chairs',dueDate:'2026-12-31',settlementTermId:'Net30',quantity:'12'}" v-slot="form">
              <div class="row">
                <div class="col-4 q-px-xs"><m-text-line id="EditInvoice_description" name="description" label="Description" v-model="form.fields.description"></m-text-line></div>
                <div class="col-4 q-px-xs"><m-date-time id="EditInvoice_dueDate" name="dueDate" type="date" label="Due Date" format="YYYY-MM-DD" v-model="form.fields.dueDate"></m-date-time></div>
                <div class="col-4 q-px-xs"><m-drop-down id="EditInvoice_settlementTermId" name="settlementTermId" label="Settlement Term" v-model="form.fields.settlementTermId"
                    :options="[{value:'Net30',label:'Net Due in 30 Days'},{value:'Net10',label:'Net Due in 10 Days'}]"></m-drop-down></div>
              </div>
              <div class="row"><div class="q-px-xs"><m-text-line id="EditInvoice_quantity" name="quantity" label="Quantity" size="5" v-model="form.fields.quantity"></m-text-line></div></div>
            </m-form>
            <div class="q-table--dense q-table--flat" style="width:400px"><div class="table q-table"><div class="tbody">
              <div class="tr"><div class="td"><div class="form-group"><m-form id="Row_0" action="/row" :fields-initial="{amount:'5',productId:'P1'}" v-slot="form">
                <div class="row no-wrap"><m-text-line id="Row_0_amount" name="amount" v-model="form.fields.amount"></m-text-line>
                <m-drop-down id="Row_0_productId" name="productId" v-model="form.fields.productId" style="width:240px"
                    :options="[{value:'P1',label:'BOSS_MNT_PRD_REWIND: Motor rewind (outside service)'}]"></m-drop-down></div></m-form></div></div>
              </div></div></div></div>
            <div class="q-table__container q-table--dense q-table--flat" style="width:600px"><div class="table q-table"><div class="tbody">
              <div class="tr">
                <div class="td"><div class="form-group"><div id="stackA">Placed by</div><div id="stackB">Joe</div></div></div>
                <div class="td"><div class="form-group"><span id="facility">Ziziwork Main Warehouse and Distribution Center of the Northern Region</span></div></div>
                <div class="td"><div class="form-group"><a id="owner" href="/owner" class="m-link-text">Ziziwork Industries Incorporated Holding Company</a>&nbsp;</div></div>
                <div class="td"><div class="form-group text-right"><span id="total" class="BigDecimal currency text-right">$1,234,567.89</span></div></div>
                <div class="td"><div class="form-group"><span id="note" class="m-wrap">A long description that is meant to take several lines in its column of the list</span></div></div>
                <div class="td"><div class="form-group"><q-btn id="receive" dense no-caps label="Receive All Items"></q-btn></div></div>
              </div></div></div></div>
            </div><script src="/libs/vue/vue.global.prod.js"></script><script src="/libs/quasar/quasar.umd.prod.js"></script>
            <script src="/js/MoquiLib.js"></script><script src="/js/WebrootVue.qvt.js"></script><script>
            const app=Vue.createApp({data(){return {appRootPath:'',moquiSessionToken:'fixture-token',loading:0};},methods:{getCsrfToken(){},addNotify(){}}});
            app.use(Quasar,{plugins:moqui.qvt.quasarPlugins(Quasar)});app.config.globalProperties.moqui=moqui;
            ['m-form','m-text-line','m-date-time','m-drop-down'].forEach(name=>app.component(name,moqui.qvt.components[name]));
            moqui.applyDensity('compact');
            window.vm=moqui.webrootVue=app.mount('#app');
            </script></body></html>`)
        page.waitFor(() => !!(window.vm && document.querySelector('#EditInvoice_settlementTermId') && document.querySelector('#receive')))
        page.waitFor(() => document.querySelector('#EditInvoice_settlementTermId').closest('.q-field').textContent.includes('Net Due in 30 Days'))
        // each field: its box (the control), its label and the top of its value's text (an input's content box, a select's chosen
        // option), rounded to the pixel
        const fields = page.evaluate(() => {
            const r = (n) => Math.round(n)
            const of = (id) => {
                const field = document.getElementById(id).closest('.q-field')
                const box = field.querySelector('.q-field__control').getBoundingClientRect()
                const labelEl = field.querySelector('.q-field__label')
                const label = labelEl ? labelEl.getBoundingClientRect() : null
                const input = field.querySelector('input:not([type="hidden"])')
                const chosen = field.classList.contains('q-select') ? Array.from(field.querySelectorAll('.q-field__native > span')).find((s) => s.textContent.trim()) : null
                let value
                if (chosen) value = chosen.getBoundingClientRect()
                else {
                    const bounds = input.getBoundingClientRect(), style = getComputedStyle(input)
                    value = { top: bounds.top + parseFloat(style.paddingTop), bottom: bounds.bottom - parseFloat(style.paddingBottom) }
                }
                return { box: { top: r(box.top), bottom: r(box.bottom), height: r(box.height) }, label: label && { bottom: r(label.bottom) },
                    value: { top: r(value.top), bottom: r(value.bottom) }, labelCut: labelEl ? labelEl.scrollWidth > labelEl.clientWidth + 1 : false }
            }
            return Object.fromEntries(['EditInvoice_description', 'EditInvoice_dueDate', 'EditInvoice_settlementTermId', 'EditInvoice_quantity', 'Row_0_amount',
                'Row_0_productId']
                .map((id) => [id, of(id)]))
        })
        for (const [id, field] of Object.entries(fields)) {
            const text = id + ' ' + JSON.stringify(field)
            assert.ok(field.value.top >= field.box.top && field.value.bottom <= field.box.bottom, 'the value inside the box: ' + text)
            if (field.label) {
                assert.ok(field.label.bottom <= field.value.top + 1, 'the label above the value: ' + text)
                assert.equal(field.box.height, 34, text)
                assert.equal(field.labelCut, false, 'the label whole: ' + text)
            } else assert.equal(field.box.height, 32, text)
        }
        // the list row: one line; the long texts clipped with an ellipsis and whole on hover; the buttons and m-wrap are not
        const row = page.evaluate(() => {
            const over = (el) => el.dispatchEvent(new MouseEvent('mouseover', { bubbles: true }))
            const facility = document.getElementById('facility'), owner = document.getElementById('owner'), receive = document.getElementById('receive')
            over(facility); over(owner)
            const line = parseFloat(getComputedStyle(facility).lineHeight) || 20
            return { facilityHigh: facility.getBoundingClientRect().height, line, clipped: facility.scrollWidth > facility.clientWidth,
                ellipsis: getComputedStyle(facility).textOverflow, title: facility.title, ownerTitle: owner.title,
                ownerHigh: owner.getBoundingClientRect().height, buttonWhole: receive.scrollWidth <= receive.clientWidth + 1,
                buttonHigh: receive.getBoundingClientRect().height,
                stacked: document.getElementById('stackB').getBoundingClientRect().top > document.getElementById('stackA').getBoundingClientRect().top,
                totalWhole: document.getElementById('total').scrollWidth <= document.getElementById('total').getBoundingClientRect().width + 1 &&
                    document.getElementById('total').getBoundingClientRect().height <= line + 1,
                noteLines: document.getElementById('note').getBoundingClientRect().height / line,
                tableWidth: facility.closest('.q-table').getBoundingClientRect().width }
        })
        assert.ok(row.clipped && row.facilityHigh <= row.line + 1 && row.ownerHigh <= row.line + 1, JSON.stringify(row))
        assert.equal(row.ellipsis, 'ellipsis')
        assert.equal(row.title, 'Ziziwork Main Warehouse and Distribution Center of the Northern Region')
        assert.equal(row.ownerTitle, 'Ziziwork Industries Incorporated Holding Company')
        assert.ok(row.totalWhole, 'a number is never cut: ' + JSON.stringify(row))
        assert.ok(row.stacked, 'a cell of two blocks keeps them stacked: ' + JSON.stringify(row))
        // on a touch screen a tap opens a clipped text whole, and a tap again closes it
        const tapped = page.evaluate(() => {
            const facility = document.getElementById('facility')
            const tap = () => facility.dispatchEvent(new PointerEvent('pointerup', { pointerType: 'touch', bubbles: true }))
            tap()
            const open = facility.getBoundingClientRect().height
            tap()
            return { open, closed: facility.getBoundingClientRect().height }
        })
        assert.ok(tapped.open > row.line * 1.5 && tapped.closed <= row.line + 1, JSON.stringify(tapped))
        assert.ok(row.buttonWhole && row.buttonHigh < 40, 'a cell of buttons keeps its width, its label on one line: ' + JSON.stringify(row))
        assert.ok(row.noteLines >= 2, 'an m-wrap field wraps: ' + JSON.stringify(row))
        assert.ok(row.tableWidth <= 601, 'the row fits its list: ' + JSON.stringify(row))
        // given room, the text is whole and its title goes
        assert.equal(page.evaluate(() => {
            document.getElementById('facility').closest('.q-table__container').style.width = '2400px'
            document.getElementById('facility').dispatchEvent(new MouseEvent('mouseover', { bubbles: true }))
            return document.getElementById('facility').hasAttribute('title')
        }), false)
    },
})
