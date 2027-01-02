// The qvt field components with Quasar, in the page: what a field's own props check before its form submits.
// WebrootVue.qvt.js starts the Vue app only when the page has #moqui-config plus Vue and Quasar. This page has none of those.
spec({ server: false, timeout: 60 })

// BOSS PR-UI-042: required on a drop-down reached its search input, which is empty once an option is chosen, so the
// browser refused a completed form. Required now checks the selected value.
// And m-editable, opened with the keyboard: its editor starts from what is saved now (load-url), and shows the answer's valueText. A
// The button of a heading stays in the heading, Space opens it too, and beside a field's label it has the label in its name. A
// refused save keeps what was typed in the editor, also when it was closed before the answer, and a second one writes over what is saved.
// What is typed before the value of now comes stays, too.
// A text area with a default by the drop-down's choice takes it while it is empty or has the one before, never over what was typed.
// A required one is refused while it is empty, at the field.
// The priority stands in a box with m-show-all, which hides what has no value until it is asked for, and then what got one no more.
feature("a required drop-down refuses an empty choice and submits a chosen one; an editable opens at its value and saves, or stays open when refused; a text area keeps what was typed over its default", {
    expect() {
        const page = browser.newPage({settleAfterAction: false})
        page.setContent(`<!doctype html><html><head><link rel="stylesheet" href="/libs/quasar/quasar.prod.css"><link rel="stylesheet" href="/css/WebrootVue.qvt.css"></head><body><div id="app">
            <m-form action="/staff" :fields-initial="{projectId:'',about:'',why:''}" v-slot="form">
                <m-drop-down id="staff-project" name="projectId" label="Project" required required-manual-select v-model="form.fields.projectId"
                    :options="[{value:'SUPP',label:'Support'},{value:'IRON',label:'IronStone'}]"></m-drop-down>
                <m-text-area id="staff-about" name="about" label="About" v-model="form.fields.about" :fields="form.fields"
                    default-url="/about" default-load-init :depends-on="{project:'projectId'}"></m-text-area>
                <m-text-area id="staff-why" name="why" label="Why" required v-model="form.fields.why"></m-text-area>
                <q-btn id="staff-submit" type="submit" label="Request"></q-btn>
            </m-form>
            <div class="m-show-all-box"><div class="m-field-text m-empty" id="other">–</div><div class="m-field-text m-empty"><span class="m-field-text-label">Priority</span>
                <m-editable id="priority" label-value="High (3)" url="/save" :url-parameters="{field:'priority'}" widget-type="select" load-url="/load" :load-parameters="{field:'priority'}"></m-editable></div>
                <m-show-all preference-key="facts"></m-show-all></div>
            <m-editable id="title" label-type="h5" label-value="Old title" url="/title" widget-type="text-line" load-url="/loadTitle"></m-editable>
            </div><script src="/libs/vue/vue.global.prod.js"></script><script src="/libs/quasar/quasar.umd.prod.js"></script>
            <script src="/js/MoquiLib.js"></script><script src="/js/WebrootVue.qvt.js"></script><script>
            [Quasar.QDialog,Quasar.QMenu].forEach(one=>{one.props.transitionDuration.default=0;});
            window.requests=[];window.abouts=[];
            const realFetch=window.fetch;window.fetch=async(url,init)=>{
                const answer=(json)=>new Response(JSON.stringify(json),{status:200,headers:{'Content-Type':'application/json'}});
                const sent=init?Object.fromEntries(new URLSearchParams(init.body)):{};
                if(String(url)==='/staff'){requests.push(sent);return answer({messageInfos:['Requested']});}
                if(String(url)==='/about'&&abouts.push(sent.project))return new Response({SUPP:'Which page?',IRON:'What for?'}[sent.project]||'',{status:200,headers:{'Content-Type':'text/plain'}});
                if(String(url)==='/load')return answer({options:[{value:'2',label:'2 (high)'},{value:'4',label:'4'}],selected:'4'});
                if(String(url)==='/save'){requests.push(sent);return answer({valueText:'High (2)',screenUrl:'/again'});}
                if(String(url)==='/loadTitle'){if(window.slow)await new Promise(resolve=>{window.come=resolve;});return answer({value:window.savedTitle||'Old title'});}
                if(String(url)==='/title'){
                    requests.push(sent);
                    if(window.held)await new Promise(resolve=>{window.release=resolve;});
                    if(sent.currentValue!==(window.savedTitle||'Old title'))return new Response(JSON.stringify({errors:'Bob set Bob title'}),
                        {status:400,headers:{'Content-Type':'application/json'}});
                    return answer({});
                }
                return realFetch(url,init);
            };
            const app=Vue.createApp({data(){return {appRootPath:'',moquiSessionToken:'fixture-token',loading:0,userId:'JD'};},
                methods:{getCsrfToken(){},addNotify(){},setPreference(key,value){(window.kept=window.kept||[]).push(key+'='+value);},setUrl(url){window.shownUrl=url;}}});
            app.use(Quasar,{plugins:moqui.qvt.quasarPlugins(Quasar)});app.config.globalProperties.moqui=moqui;
            ['m-form','m-drop-down','m-text-area','m-editable','m-show-all'].forEach(name=>app.component(name,moqui.qvt.components[name]));
            window.vm=moqui.webrootVue=app.mount('#app');
            </script></body></html>`)
        page.waitFor(() => window.vm && document.querySelector('#staff-submit'))
        assert.equal(page.evaluate(() => document.querySelectorAll('#app input[required]').length), 0, 'no native required on the search input')
        page.locator('#staff-submit').click()
        page.waitFor(() => document.body.textContent.includes('Please select an option'))
        assert.equal(page.evaluate(() => requests.length), 0, 'an empty choice is refused')
        page.locator('#staff-project').click()
        page.locator('.q-menu').getByText('Support', {exact: true}).click()
        // a menu that closes gives the focus back to its field
        page.waitFor(() => !document.querySelector('.q-menu'))
        page.locator('#staff-submit').click()
        page.waitFor(() => document.activeElement.id === 'staff-why' && document.activeElement.closest('.q-field').textContent.includes('Required'))
        assert.equal(page.evaluate(() => requests.length), 0, 'an empty required text is refused')
        page.locator('#staff-why').fill('A new page')
        page.locator('#staff-submit').click()
        page.waitFor(() => requests.length === 1)
        assert.equal(page.evaluate(() => requests[0].projectId), 'SUPP')
        const about = () => page.evaluate(() => document.querySelector('#staff-about').value)
        const choose = (label) => { page.locator('#staff-project').click(); page.locator('.q-menu').getByText(label, {exact: true}).click() }
        page.waitFor(() => document.querySelector('#staff-about').value === 'Which page?')
        choose('IronStone')
        page.waitFor(() => document.querySelector('#staff-about').value === 'What for?')
        page.locator('#staff-about').fill('What for? For the demo')
        choose('Support')
        page.waitFor(() => abouts.length >= 3 && abouts[abouts.length - 1] === 'SUPP')
        // its answer is there at once, and the field a tick later
        page.evaluate(() => new Promise((resolve) => setTimeout(() => resolve(true), 25)))
        assert.equal(about(), 'What for? For the demo', 'typed text stays')

        // [the button, the row of the priority, the other row] as they are shown
        const shown = () => page.evaluate(() => { const button = document.querySelector('.m-show-all')
            return [button.querySelector('.block').textContent + ' ' + button.getAttribute('aria-expanded')].concat(['priority', 'other'].map((id) => !!document.getElementById(id).offsetParent)) })
        const toggle = () => { const before = shown()[0]; page.locator('.m-show-all').click(); page.waitFor((was) => !document.querySelector('.m-show-all').textContent.includes(was), before.split(' ').slice(0, 2).join(' ')) }
        assert.deepEqual(shown(), ['Show all fields false', false, false])
        toggle()
        assert.deepEqual(shown(), ['Show fewer true', true, true])
        assert.deepEqual(page.evaluate(() => document.getElementById('priority').getAttribute('aria-labelledby').split(' ').map((id) => document.getElementById(id).textContent)), ['Priority', 'High (3)'])
        assert.equal(page.evaluate(() => { const title = document.getElementById('title'); return title.parentElement.tagName + title.parentElement.getAttribute('role') + title.getAttribute('aria-labelledby') }), 'H5nullnull')
        page.evaluate(() => { document.getElementById('priority').focus(); return true })
        page.keyboard.press('Enter')
        page.waitFor(() => /4/.test((document.querySelector('.q-popup-edit .q-field__native') || {}).textContent))
        page.locator('.q-popup-edit .q-select').click()
        page.locator('.q-menu').getByText('2 (high)', {exact: true}).click()
        page.locator('.q-popup-edit').getByText('Save', {exact: true}).click()
        page.waitFor(() => document.getElementById('priority').textContent === 'High (2)')
        assert.deepEqual(page.evaluate(() => [requests[1].field, requests[1].currentValue, requests[1].value, shownUrl]), ['priority', '4', '2', '/again'])
        toggle()
        assert.deepEqual(shown(), ['Show all fields false', true, false], 'what got a value stays')
        assert.deepEqual(page.evaluate(() => kept), ['facts=all', 'facts=some'])

        page.allowProblems(/^notification: warning Bob set Bob title at/)
        const field = '.q-popup-edit input'
        const save = () => page.locator('.q-popup-edit').getByText('Save', {exact: true}).click()
        page.evaluate(() => { document.getElementById('title').focus(); return true })
        page.keyboard.press('Space')
        // Save can be pressed once the value of now is there
        page.waitFor(() => (document.querySelector('.q-popup-edit input') || {}).value === 'Old title' && !document.querySelector('.q-popup-edit .q-btn[disabled]'))
        page.evaluate(() => { window.savedTitle = 'Bob title'; window.held = true; return true })
        page.locator(field).fill('My title')
        save()
        page.waitFor(() => !!window.release)
        page.locator('.q-popup-edit').getByText('Cancel', {exact: true}).click()
        page.waitFor(() => !document.querySelector('.q-popup-edit'))
        page.evaluate(() => { window.held = false; window.release(); return true })
        page.waitFor(() => (document.querySelector('.q-popup-edit input') || {}).value === 'My title')
        page.waitFor(() => !document.querySelector('.q-popup-edit .q-btn[disabled]'))
        assert.equal(page.evaluate(() => document.getElementById('title').textContent), 'Old title')
        page.evaluate(() => { window.savedTitle = 'Ann title'; return true })
        save()
        page.waitFor(() => requests.length === 4)
        page.waitFor(() => !document.querySelector('.q-popup-edit .q-btn[disabled]') && !document.querySelector('.q-popup-edit .q-btn--loading'))
        assert.equal(page.evaluate(() => document.querySelector('.q-popup-edit input').value), 'My title', 'open with what was typed')
        save()
        page.waitFor(() => document.getElementById('title').textContent === 'My title' && !document.querySelector('.q-popup-edit'))
        assert.deepEqual(page.evaluate(() => requests.slice(2).map(sent => sent.currentValue)), ['Old title', 'Bob title', 'Ann title'])
        // on a slow line what is typed before the value of now is there stays, and is saved as a change of that value
        page.evaluate(() => { window.savedTitle = 'Eve title'; window.slow = true; document.getElementById('title').focus(); return true })
        page.keyboard.press('Space')
        page.waitFor(() => !!window.come && !!document.querySelector('.q-popup-edit input'))
        page.locator(field).fill('Our title')
        page.evaluate(() => { window.slow = false; window.come(); return true })
        page.waitFor(() => !document.querySelector('.q-popup-edit .q-btn[disabled]'))
        assert.equal(page.evaluate(() => document.querySelector('.q-popup-edit input').value), 'Our title')
        save()
        page.waitFor(() => document.getElementById('title').textContent === 'Our title' && !document.querySelector('.q-popup-edit'))
        assert.equal(page.evaluate(() => requests[requests.length - 1].currentValue), 'Eve title')
        // and what was typed and not saved is gone when it is opened again
        page.evaluate(() => { window.savedTitle = 'Our title'; document.getElementById('title').focus(); return true })
        page.keyboard.press('Space')
        page.waitFor(() => !!document.querySelector('.q-popup-edit input') && !document.querySelector('.q-popup-edit .q-btn[disabled]'))
        page.locator(field).fill('No title')
        page.locator('.q-popup-edit').getByText('Cancel', {exact: true}).click()
        page.waitFor(() => !document.querySelector('.q-popup-edit'))
        page.keyboard.press('Space')
        page.waitFor(() => (document.querySelector('.q-popup-edit input') || {}).value === 'Our title')
    },
})

// F1 (plans/archive/MR-Upgrade-Framework.md): under compact density a form-single field that only shows a value (compact-text, which the macros
// write in an m-field-ro box) is its label and value as text (a dt and a dd, no field box), an id in the mono font and a number right aligned, and a run of them flows into columns; a field with an
// input keeps its box and its row. Comfortable draws the read-only box again, at once.
feature("compact density draws a field that only shows a value as label and value text, in columns", {
    expect() {
        const page = browser.newPage({ viewport: { width: 1440, height: 900 }, settleAfterAction: false })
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

// Round 2 browser check (plans/archive/MR-Upgrade-Framework.md): under compact a form-single's field drew its value outside its box (a
// drop-down's chosen option under it) or over its label (a text, a date), and a narrow field cut its label. Each value is inside its
// box and under its label, the label whole; a list row editor's field without a label is 32 px with its value inside (a narrow
// drop-down's long option cut on its line, not pushing its search input to a second).
// Round 3 (docs/ui/Qvt-Client.md, Lists by width): a list's long text wraps rather than being cut, while an id, a date, an amount, a
// status and a button keep their line whole (m-wrap lets one wrap); m-clip keeps a text to one line, whole on hover or a tap. The
// list's columns fit its width: the largest priority number goes first (a declared one, else by the column's kind and width), the
// +n control in its header shows them, and they come back as it widens.
feature("compact fields keep their value inside the box; a list's text wraps and its columns fit its width", {
    expect() {
        const page = browser.newPage({viewport: {width: 1700, height: 900}, settleAfterAction: false})
        page.setContent(`<!doctype html><html><head><link rel="stylesheet" href="/libs/quasar/quasar.prod.css"><link rel="stylesheet" href="/css/WebrootVue.qvt.css">
            <link rel="stylesheet" href="/libs/material-icons/material-icons.css"></head>
            <body><div id="app" style="width:2450px">
            <m-form id="EditInvoice" action="/update" :fields-initial="{description:'Office chairs',dueDate:'2026-12-31',settlementTermId:'Net30',quantity:'12'}" v-slot="form">
              <div class="row" style="width:1100px">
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
              </div>
              <div class="tr"><div class="td"><div class="form-group" style="width:80px"><span id="span" class="Timestamp m-wrap">2026-12-05 03:08 to 2026-12-09 17:45</span></div></div></div>
            </div></div></div>
            <div id="list" class="q-table__container q-table--dense q-table--flat" style="width:1600px"><div role="grid" class="table q-table"
                data-list-query="placedDate_from=2026-12-01" v-m-columns="{fields:[['orderId'],['statusId'],['customerId'],['total'],['placedDate'],['facilityId'],['note'],['receive']],priorities:[0,0,2]}">
              <div role="rowgroup" class="thead"><div role="row" class="tr"><div role="columnheader" class="th m-sel"><q-checkbox dense size="sm" :model-value="false"></q-checkbox></div>
                <div role="columnheader" class="th"><div class="form-title">Order</div></div><div role="columnheader" class="th"><div class="form-title">Status</div></div>
                <div role="columnheader" class="th"><div class="form-title">Customer</div></div><div role="columnheader" class="th"><div class="form-title">Total</div></div>
                <div role="columnheader" class="th"><div class="form-title">Placed</div></div><div role="columnheader" class="th"><div class="form-title">Facility</div></div>
                <div role="columnheader" class="th"><div class="form-title">Note</div></div><div role="columnheader" class="th"><div class="form-title"></div></div>
              </div></div>
              <div role="rowgroup" class="tbody"><div role="row" class="tr" tabindex="0"><div role="gridcell" class="td"><q-checkbox dense size="sm" :model-value="false"></q-checkbox></div>
                <div role="gridcell" class="td"><div class="form-group"><a id="order" href="/order" class="m-link-text">CS_SO_PICK</a></div></div>
                <div role="gridcell" class="td"><div class="form-group"><span id="status" class="m-status">In Progress</span></div></div>
                <div role="gridcell" class="td"><div class="form-group"><a id="owner" href="/owner" class="m-link-text">Biziwork Industries Incorporated Holding Company</a>&nbsp;</div></div>
                <div role="gridcell" class="td"><div class="form-group text-right"><span id="total" class="BigDecimal currency text-right">$1,234,567.89</span></div></div>
                <div role="gridcell" class="td"><div class="form-group"><span id="placed" class="Timestamp">2026-12-05 03:08</span></div></div>
                <div role="gridcell" class="td"><div class="form-group"><span id="facility">Biziwork Main Warehouse and Distribution Center of the Northern Region</span></div></div>
                <div role="gridcell" class="td"><div class="form-group"><span id="note" class="m-clip">A long description kept to one line in its column of the list, whole on hover</span></div></div>
                <div role="gridcell" class="td"><div class="form-group"><q-btn id="receive" dense no-caps label="Receive All Items"></q-btn></div></div>
              </div><div role="row" class="tr" id="short" tabindex="-1"><div role="gridcell" class="td"><q-checkbox dense size="sm" :model-value="true"></q-checkbox></div>
                <div role="gridcell" class="td"><div class="form-group"><a href="/order2" class="m-link-text">CS_SO_HELD</a></div></div>
                <div role="gridcell" class="td"><div class="form-group"><span class="m-status">Held</span></div></div>
                <div role="gridcell" class="td"><div class="form-group"><a href="/joe" class="m-link-text">Joe Public</a></div></div>
                <div role="gridcell" class="td"><div class="form-group text-right"><span class="BigDecimal currency text-right">$15.00</span></div></div>
                <div role="gridcell" class="td"><div class="form-group"><span class="Timestamp">2026-12-05 03:08</span></div></div>
                <div role="gridcell" class="td"><div class="form-group"><span>Retail</span></div></div>
                <div role="gridcell" class="td"><div class="form-group"><span class="m-clip">Short</span></div></div>
                <div role="gridcell" class="td"><div class="form-group"><q-btn dense no-caps label="Receive"></q-btn></div></div>
              </div></div>
            </div></div>
            <div class="form-list-nav-row row items-center" style="width:680px">
              <div class="col-xs-12 col-sm-6"></div><div class="col-xs-12 col-sm-6"><div class="row">
                <q-space></q-space><m-form-go-page id-val="Pager" :max-index="185"></m-form-go-page>
                <m-form-paginate :paginate="{count:7427,pageIndex:0,pageMaxIndex:185,pageRangeLow:1,pageRangeHigh:40}"></m-form-paginate>
              </div></div>
            </div>
            <div id="qvueBox" style="width:140px"><m-form-list name="Qvue" :rows="[{a:'one',b:'a longer text of a few words in its column'}]" skip-form selection>
              <template v-slot:header><div class="th">A</div><div class="th">B</div></template>
              <template v-slot:row="{fields}"><div class="td">{{fields.a}}</div><div class="td">{{fields.b}}</div></template>
            </m-form-list></div>
            <div class="q-table__container q-table--dense q-table--flat" style="width:560px"><div role="grid" class="table q-table" id="dates" v-m-columns="{fields:[['a'],['b'],['c'],['d']]}">
              <div role="rowgroup" class="thead"><div role="row" class="tr"><div v-for="n in ['Sequence number','From','Through','Remove it']" role="columnheader" class="th">{{n}}</div></div></div>
              <div role="rowgroup" class="tbody"><div role="row" class="tr"><div role="gridcell" class="td">BOSS_PRD_CATALOG_1</div>
                <div v-for="n in 2" role="gridcell" class="td"><m-date-time :name="'d'+n" :id="'d'+n" label="From Date" model-value="2025-12-31 23:00"></m-date-time></div>
                <div role="gridcell" class="td"><button class="q-btn">Remove it now</button></div></div></div></div></div>
            <div id="holder" class="row" style="width:500px"><div class="col-auto"><div class="q-table__container q-table--dense q-table--flat">
              <div role="grid" class="table q-table" id="auto" v-m-columns="{fields:[['a'],['b'],['c']]}">
                <div role="rowgroup" class="thead"><div role="row" class="tr"><div role="columnheader" class="th"><div class="form-title">A</div></div>
                  <div role="columnheader" class="th"><div class="form-title">B</div></div><div role="columnheader" class="th"><div class="form-title">C</div></div></div></div>
                <div role="rowgroup" class="tbody"><div role="row" class="tr"><div role="gridcell" class="td"><a href="/a">A-1</a></div>
                  <div role="gridcell" class="td">${'a name of a few words '.repeat(5)}</div><div role="gridcell" class="td">${'a longer text of several words '.repeat(6)}</div></div></div>
              </div></div></div></div>
            </div><script src="/libs/vue/vue.global.prod.js"></script><script src="/libs/quasar/quasar.umd.prod.js"></script>
            <script src="/js/MoquiLib.js"></script><script src="/js/WebrootVue.qvt.js"></script><script>
            const app=Vue.createApp({data(){return {appRootPath:'',moquiSessionToken:'fixture-token',loading:0};},
                methods:{getCsrfToken(){},addNotify(){},setParameters(params){window.pageRequest=params;}}});
            app.use(Quasar,{plugins:moqui.qvt.quasarPlugins(Quasar)});app.config.globalProperties.moqui=moqui;
            ['m-form','m-text-line','m-date-time','m-drop-down','m-form-list','m-form-link','m-form-paginate','m-form-go-page'].forEach(name=>app.component(name,moqui.qvt.components[name]));
            app.directive('m-columns', moqui.qvt.columnsDirective);
            moqui.applyDensity('compact');
            window.vm=moqui.webrootVue=app.mount('#app');
            </script></body></html>`)
        page.waitFor(() => !!(window.vm && document.querySelector('#EditInvoice_settlementTermId') && document.querySelector('#receive')))
        assert.ok(page.evaluate(() => {
            const field = document.querySelector('input[name="pageIndex"]').closest(".q-field").getBoundingClientRect()
            const buttons = Array.from(document.querySelectorAll(".q-pagination button"))
            return buttons.length > 4 && buttons.every(button => {
                const rect = button.getBoundingClientRect()
                return Math.abs(rect.top + rect.height / 2 - field.top - field.height / 2) < 4
            })
        }), "the pager uses the empty toolbar space and keeps page numbers on one line")
        const pageNumber = page.locator('input[name="pageIndex"]')
        pageNumber.fill("0")
        pageNumber.press("Enter")
        page.waitFor(() => document.querySelector(".m-form-go-page .q-field--error") && !window.pageRequest, {timeout: 2})
        pageNumber.fill("2")
        page.locator('[aria-label="Go to page"]').click()
        page.waitFor(() => window.pageRequest && pageRequest.pageIndex === 1, {timeout: 2})
        pageNumber.fill("3")
        pageNumber.press("Enter")
        page.waitFor(() => pageRequest.pageIndex === 2, {timeout: 2})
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
        // the list at a width: the columns left out (by title), the +n control's text and title, and each cell's lines
        const at = (width) => {
            page.evaluate((w) => { document.getElementById('list').style.width = w + 'px' }, width)
            // fitted to that room (the box's width, its ResizeObserver, then the next frame)
            page.waitFor((w) => document.querySelector('#list .table')._mColsRoom === w, { arg: width })
            return page.evaluate(() => {
                const line = 18
                const lines = (id) => Math.round(document.getElementById(id).getBoundingClientRect().height / line)
                const more = document.querySelector('#list .m-cols-more-btn')
                return { off: Array.from(document.querySelectorAll('#list .th.m-col-off')).map((th) => th.textContent.trim()),
                    cellsOff: document.querySelectorAll('#list .td.m-col-off').length, more: more ? more.textContent : null, moreTitle: more ? more.title : null,
                    owner: lines('owner'), facility: lines('facility'), total: lines('total'), placed: lines('placed'), status: lines('status'),
                    short: Math.round(document.getElementById('short').getBoundingClientRect().height),
                    scrolls: document.getElementById('list').scrollWidth > document.getElementById('list').clientWidth + 1 }
            })
        }
        const wide = at(1600)
        assert.deepEqual(wide.off, [], 'all columns fit: ' + JSON.stringify(wide))
        assert.equal(wide.more, null)
        assert.ok(wide.facility === 2 && wide.placed === 1 && wide.total === 1, 'a long name wraps before a column goes: ' + JSON.stringify(wide))
        // an m-clip text: one line, cut with an ellipsis, whole on hover; on a touch screen a tap opens it and a tap again closes it
        const clip = page.evaluate(() => {
            const note = document.getElementById('note')
            note.dispatchEvent(new MouseEvent('mouseover', { bubbles: true }))
            const tap = () => note.dispatchEvent(new PointerEvent('pointerup', { pointerType: 'touch', bubbles: true }))
            const one = note.getBoundingClientRect().height
            tap()
            const open = note.getBoundingClientRect().height
            tap()
            return { cut: note.scrollWidth > note.clientWidth, ellipsis: getComputedStyle(note).textOverflow, title: note.title, one, open, closed: note.getBoundingClientRect().height }
        })
        assert.ok(clip.cut && clip.one <= 19 && clip.ellipsis === 'ellipsis', JSON.stringify(clip))
        assert.equal(clip.title, 'A long description kept to one line in its column of the list, whole on hover')
        assert.ok(clip.open > 30 && clip.closed <= 19, JSON.stringify(clip))
        // narrower: the m-clip note goes first (5, the rightmost of the longest texts), the facility's name takes two lines, the id,
        // the amount, the date and the status keep theirs; the +n control names what is left out
        const middle = at(1100)
        assert.deepEqual(middle.off, ['Note'], JSON.stringify(middle))
        assert.equal(middle.cellsOff, 2)
        assert.equal(middle.more, '+1')
        assert.match(middle.moreTitle, /: Note$/)
        assert.ok(middle.facility === 2 && middle.total === 1 && middle.placed === 1 && middle.status === 1, JSON.stringify(middle))
        assert.ok(!middle.scrolls, 'the list fits: ' + JSON.stringify(middle))
        // narrower still: of the columns of priority 2 (the facility as the first column of text), the rightmost go, the button and
        // the facility; the date (3) stays, as the list is filtered by it (placedDate_from), and so do the status, the customer
        // (declared 2) and the total
        const narrow = at(640)
        assert.deepEqual(narrow.off, ['Facility', 'Note', ''], JSON.stringify(narrow))
        assert.equal(narrow.more, '+3')
        assert.match(narrow.moreTitle, /: Facility, Note$/)
        assert.ok(narrow.owner >= 2 && narrow.total === 1 && narrow.status === 1 && narrow.placed === 1, JSON.stringify(narrow))
        // a compact row of one line, with its checkbox and a dense button, is 24 px at every width
        assert.deepEqual([wide.short, middle.short, narrow.short], [24, 24, 24], JSON.stringify({ wide, middle, narrow }))
        // the +n control shows every column (the list scrolls sideways), and again fits them
        page.evaluate(() => { document.querySelector('#list .m-cols-more-btn').click(); return true })
        page.waitFor(() => document.querySelectorAll('#list .m-col-off').length === 0)
        assert.equal(page.evaluate(() => document.querySelector('#list .m-cols-more-btn').getAttribute('aria-expanded')), 'true')
        // a measure again (rows drawn anew, a density change) keeps where the shown-all list was scrolled
        assert.equal(page.evaluate(async () => {
            const list = document.getElementById('list'), table = list.querySelector('.table')
            list.scrollLeft = 150
            moqui.listColumns.schedule(table, true)
            await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)))
            return list.scrollLeft
        }), 150)
        page.evaluate(() => { document.querySelector('#list .m-cols-more-btn').click(); return true })
        page.waitFor(() => document.querySelectorAll('#list .th.m-col-off').length === 3)
        // the shown-all list scrolls sideways; the fit again keeps the page where it was
        // wider than before: every column back, no control, and given the room a name is one line
        const back = at(2400)
        assert.deepEqual(back.off, [], JSON.stringify(back))
        assert.equal(back.more, null)
        assert.ok(back.owner === 1 && back.facility === 1, JSON.stringify(back))
        // a list in a box that follows its content (a col-auto) reads its room from the row around it, so what it left out comes back
        // as the row widens; measured under a transform (a dialog opening at scale 0) its columns have their layout widths
        const auto = page.evaluate(async () => {
            const frames = () => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => requestAnimationFrame(resolve))))
            const table = document.getElementById('auto'), holder = document.getElementById('holder')
            const off = () => Array.from(table.querySelectorAll('.th.m-col-off')).map((th) => th.textContent.trim())
            await frames()
            const narrow = off()
            holder.style.width = '2000px'
            await frames()
            const wide = off()
            const needs = table._mCols.map((column) => Math.round(column.need))
            holder.style.transform = 'scale(0.01)'
            moqui.listColumns.schedule(table, true)
            await frames()
            const scaled = table._mCols.map((column) => Math.round(column.need))
            holder.style.transform = ''
            return { narrow, wide, needs, scaled }
        })
        assert.deepEqual([auto.narrow, auto.wide], [['C'], []], JSON.stringify(auto))
        assert.deepEqual(auto.scaled, auto.needs, JSON.stringify(auto))
        // a column left out for the rows before (the page drawn in place with another record) shows as soon as it fits with those of now,
        // with no more room than a list just drawn needs
        const again = page.evaluate(async () => {
            const frames = () => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => requestAnimationFrame(resolve))))
            const table = document.getElementById('auto'), holder = document.getElementById('holder')
            const off = () => Array.from(table.querySelectorAll('.th.m-col-off')).map((th) => th.textContent.trim())
            const cell = table.querySelectorAll('.tbody .td')[2]
            const text = async (words) => { cell.textContent = words; moqui.listColumns.changed(table, table._mColsDeclared); await frames(); return off() }
            await text('short')
            holder.style.width = Math.ceil(holder.offsetWidth - table._mColsRoom + table._mCols.reduce((sum, column) => sum + column.need, 0) + 10) + 'px'
            await frames()
            return [off(), await text('a longer text of several words '.repeat(6)), await text('short')]
        })
        assert.deepEqual(again, [[], ['C'], []])
        // the columns are those of the rows, whatever was left out before: another text of the same length is measured again, and the
        // +n control takes nothing of the width of the fields in a row
        const same = page.evaluate(async () => {
            const frames = () => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => requestAnimationFrame(resolve))))
            const table = document.getElementById('auto'), holder = document.getElementById('holder'), cell = table.querySelectorAll('.tbody .td')[2]
            const seen = []
            for (const letter of ['i', 'W', 'i']) {
                cell.textContent = (letter.repeat(9) + ' ').repeat(3)
                moqui.listColumns.changed(table, table._mColsDeclared)
                await frames()
                seen.push(table._mCols[2].need)
            }
            const fields = document.getElementById('dates'), needs = () => fields._mCols.map((column) => Math.round(column.need)).join()
            await frames()
            const without = needs()
            fields.querySelector('.thead .tr').insertAdjacentHTML('beforeend', '<div class="th m-cols-more"><button type="button">+1</button></div>')
            moqui.listColumns.schedule(fields, true)
            await frames()
            return { seen, without, beside: needs() }
        })
        assert.ok(same.seen[1] > same.seen[0] && same.seen[2] === same.seen[0], JSON.stringify(same))
        assert.equal(same.beside, same.without, JSON.stringify(same))
        // a .qvue's list (m-form-list) fits its columns by the defaults: narrow, its text column goes (its selection column kept out
        // of the room), and it comes back as its box widens
        const qvue = page.evaluate(async () => {
            const frames = () => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => requestAnimationFrame(resolve))))
            const table = document.getElementById('Qvue_table'), box = document.getElementById('qvueBox')
            const off = () => Array.from(table.querySelectorAll('.thead [role="columnheader"]:not(.m-cols-more)')).map((th) => th.classList.contains('m-col-off'))
            await frames()
            const narrow = { off: off(), more: !!table.querySelector('.m-cols-more-btn') }
            box.style.width = '1000px'
            await frames()
            return { narrow, wide: { off: off(), more: !!table.querySelector('.m-cols-more-btn') } }
        })
        assert.deepEqual(qvue, { narrow: { off: [false, false, true], more: true }, wide: { off: [false, false, false], more: false } })
        // m-wrap lets a date wrap where its cell is narrow; a button keeps its label on one line
        const other = page.evaluate(() => ({ span: document.getElementById('span').getBoundingClientRect().height,
            button: document.getElementById('receive').getBoundingClientRect().height }))
        assert.ok(other.span > 30 && other.button < 40, JSON.stringify(other))
    },
})

feature("Enter in a list row's one-line text area that grows saves the row, Shift+Enter breaks the line; elsewhere Enter breaks it", {
    expect() {
        const page = browser.newPage({settleAfterAction: false})
        page.setContent(`<!doctype html><html><head><link rel="stylesheet" href="/libs/quasar/quasar.prod.css"></head><body><div id="app">
            <div class="table"><div class="tbody"><div class="tr"><m-form action="/row" :fields-initial="{action:'Pack'}" v-slot="form">
                <div class="td"><m-text-area id="row-action" name="action" rows="1" autogrow v-model="form.fields.action"></m-text-area></div>
                <div class="td"><q-btn type="submit" label="Save"></q-btn></div></m-form></div></div></div>
            <m-form action="/form" :fields-initial="{note:'Pack'}" v-slot="form">
                <m-text-area id="form-note" name="note" rows="1" autogrow v-model="form.fields.note"></m-text-area><q-btn type="submit" label="Save"></q-btn></m-form>
            </div><script src="/libs/vue/vue.global.prod.js"></script><script src="/libs/quasar/quasar.umd.prod.js"></script>
            <script src="/js/MoquiLib.js"></script><script src="/js/WebrootVue.qvt.js"></script><script>
            window.requests=[];
            window.fetch=async(url,init)=>{requests.push(url+' '+Object.fromEntries(new URLSearchParams(init.body)).action);
                return new Response('{}',{status:200,headers:{'Content-Type':'application/json'}});};
            const app=Vue.createApp({data(){return {appRootPath:'',moquiSessionToken:'fixture-token',loading:0,userId:'JD'};},methods:{getCsrfToken(){},addNotify(){},setUrl(){}}});
            app.use(Quasar,{plugins:moqui.qvt.quasarPlugins(Quasar)});app.config.globalProperties.moqui=moqui;
            ['m-form','m-text-area'].forEach(name=>app.component(name,moqui.qvt.components[name]));
            window.vm=moqui.webrootVue=app.mount('#app');
            </script></body></html>`)
        page.waitFor(() => window.vm && document.querySelector('textarea[name=note]'))
        const type = (name, keys) => { page.locator(`textarea[name=${name}]`).click(); keys.forEach((key) => page.press(key)) }
        type('note', ['End', 'Enter'])
        type('action', ['End', 'Shift+Enter'])
        assert.deepEqual(page.evaluate(() => [document.querySelector('textarea[name=note]').value, document.querySelector('textarea[name=action]').value, requests.length]),
            ['Pack\n', 'Pack\n', 0])
        page.press('x')
        page.press('Enter')
        page.waitFor(() => requests.length === 1)
        assert.deepEqual(page.evaluate(() => requests.map((sent) => sent.replace(/\r/g, ''))), ['/row Pack\nx'])
    },
})

feature("the preview of a Markdown text area stands in place of its text, its links those of the page; the server's error brings the text back", {
    expect() {
        const page = browser.newPage({settleAfterAction: false})
        page.setContent(`<!doctype html><html><head><link rel="stylesheet" href="/libs/quasar/quasar.prod.css"></head><body><div id="app">
            <m-text-area id="body" name="body" label="Body" editor-type="md" rows="20" v-model="text" wiki-links :resolve-link="resolve" @link="follow"></m-text-area>
            <m-text-area ref="long" id="long" name="long" label="Long" editor-type="md" highlight rows="5" v-model="long" @save="saves++"></m-text-area>
            </div><script src="/libs/vue/vue.global.prod.js"></script><script src="/libs/quasar/quasar.umd.prod.js"></script>
            <script src="/js/MoquiLib.js"></script><script src="/js/WebrootVue.qvt.js"></script><script>
            window.form=Vue.reactive({fieldErrors:{},fieldChanged:()=>false});
            // the code editor is held until the spec lets it load
            const load=moqui.loadScript,held=new Promise(resolve=>{window.release=resolve;});
            moqui.loadScript=(src,...more)=>src==='/js/WebrootCode.js'?held.then(()=>load(src,...more)):load(src,...more);
            const app=Vue.createApp({provide:{mForm:form},data(){return {text:'',long:'one\\ntwo',saves:0,followed:[]};},methods:{
                resolve:(href)=>'/page?at='+href,follow(link){link.preventDefault();this.followed.push(link.href);}}});
            app.use(Quasar);['m-text-area','m-markdown','m-diagram-zoom'].forEach(name=>app.component(name,moqui.qvt.components[name]));window.vm=app.mount('#app');
            </script></body></html>`)
        const now = () => page.evaluate(() => {
            const area = document.getElementById('body'), shown = document.querySelector('.markdown-preview .m-markdown-body'), button = document.querySelector('.q-btn')
            return {text: area.offsetParent !== null, preview: shown ? shown.innerHTML.trim() : null, off: button.disabled, name: button.getAttribute('aria-label')}
        })
        page.waitFor(() => !!(window.vm && document.getElementById('body')))
        assert.deepEqual(now(), {text: true, preview: null, off: true, name: 'Preview'})
        page.evaluate(async () => {vm.text = 'Some **bold** [[Page]]';await Vue.nextTick();return true})
        page.locator('.q-btn').click()
        page.waitFor(() => !!document.querySelector('.markdown-preview a'))
        const shown = now()
        assert.deepEqual([shown.text, shown.off, shown.name, shown.preview.includes('<strong>bold</strong>')], [false, false, 'Edit', true])
        page.locator('.markdown-preview a').click()
        assert.equal(page.evaluate(() => vm.followed.join()), '/page?at=wiki:Page')
        page.evaluate(async () => {form.fieldErrors = {body: 'Too short'};await Vue.nextTick();return true})
        assert.deepEqual(now(), {text: true, preview: null, off: false, name: 'Preview'})
        // with highlight: a text area first; the caret and what is typed go over to the code editor, whose Mod-S is a save
        page.evaluate(() => {const area = document.getElementById('long');area.focus();area.setSelectionRange(3, 3);release();return area.tagName})
        page.waitFor(() => document.activeElement.classList.contains('cm-content'))
        page.press('x')
        page.press('Control+s')
        assert.deepEqual(page.evaluate(() => [vm.long, vm.saves, document.activeElement.id, document.querySelector('input[name=long]').value]), ['onex\ntwo', 1, 'long', 'onex\ntwo'])
        page.evaluate(() => {document.activeElement.blur();vm.$refs.long.focusText(true);return true})
        page.press('y')
        assert.equal(page.evaluate(() => vm.long), 'onex\ntwoy')
    },
})

// A service refuses with CODE[field]: words. The page's answer has the words in errors, and each of a field in fieldRefusals too.
// Every refusal is told once: at its field where the form shows one there, else as a notification. The code is in neither.
// A form that is sent again before its first answer (Enter in a form without a submit button) tells of each.
feature("a refusal that names a field is shown at it, and as a message where the form does not show the field; a form sent twice tells of each refusal", {
    expect() {
        const page = browser.newPage({settleAfterAction: false})
        page.allowProblems(/warning|request failed|status of 400/)
        page.setContent(`<!doctype html><html><head><link rel="stylesheet" href="/libs/quasar/quasar.prod.css"></head><body><div id="app">
            <m-form ref="edit" action="/edit" :fields-initial="{moquiFormName:'Edit',title:'',partyId:'P1',hiddenReason:'',agree:'N',page:'',note:''}" v-slot="form">
                <m-text-line id="title" name="title" label="Title" v-model="form.fields.title"></m-text-line>
                <div style="display:none"><m-text-line id="hiddenReason" name="hiddenReason" label="Reason" v-model="form.fields.hiddenReason"></m-text-line></div>
                <m-check id="agree" name="agree" single-label="Agree" true-value="Y" false-value="N" v-model="form.fields.agree"></m-check>
                <m-text-area id="page" name="page" label="Page" editor-type="html" v-model="form.fields.page"></m-text-area>
                <m-text-area id="note" name="note" label="Note" v-model="form.fields.note"></m-text-area>
            </m-form></div><script src="/libs/vue/vue.global.prod.js"></script><script src="/libs/quasar/quasar.umd.prod.js"></script>
            <script src="/js/MoquiLib.js"></script><script src="/js/WebrootVue.qvt.js"></script><script>
            window.told=[];window.waiting=[];window.answers=[];window.sentTold=[];
            window.fetch=()=>new Promise(resolve=>waiting.push((body,status)=>resolve(new Response(JSON.stringify(body),
                {status:status||400,headers:{'Content-Type':'application/json'}}))));
            const app=Vue.createApp({data(){return {appRootPath:'',moquiSessionToken:'t',loading:0};},
                methods:{getCsrfToken(){},addNotify(message){told.push(message);},setUrl(){}}});
            app.use(Quasar,{plugins:moqui.qvt.quasarPlugins(Quasar)});app.config.globalProperties.moqui=moqui;
            ['m-form','m-text-line','m-text-area','m-check','m-field'].forEach(name=>app.component(name,moqui.qvt.components[name]));
            window.vm=moqui.webrootVue=app.mount('#app');
            moqui.onFormAnswer(({ok,json})=>answers.push([ok,json&&json.errors||null]));
            moqui.onFormSent((form,sending)=>sentTold.push(sending));
            </script></body></html>`)
        page.waitFor(() => window.vm && document.querySelector("#title"))
        const texts = {
            title: "Write a title",
            partyId: "The party is closed",
            hiddenReason: "Give a reason",
            agree: "Tick the box",
            page: "Write the page",
            note: "Write a title",
            other: "Write a title"
        }
        const body = {
            errors: Object.values(texts).concat("The order is closed").join("\n"),
            fieldRefusals: Object.entries(texts).map(([field, message]) => ({field, message})),
            reasonCodes: ["VALUE_INVALID", "ORDER_CLOSED"]
        }
        const at = (id) =>
            page.evaluate((of) => document.getElementById(of).closest(".q-field").querySelector(".q-field__messages").textContent, id)
        page.evaluate(() => { vm.$refs.edit.submitForm(); return true })
        page.waitFor(() => waiting.length === 1)
        page.evaluate((answer) => { waiting.shift()(answer); return true }, body)
        page.waitFor(() => !moqui.formsSending.size && told.length > 0 && !!document.querySelector("#title").closest(".q-field--error"))
        assert.equal(at("title"), "Write a title")
        assert.equal(at("note"), "Write a title")
        // the same words of a field the form has not are one line more, and not one of those above
        assert.deepEqual(page.evaluate(() => told), [
            ["The party is closed", "Give a reason", "Tick the box", "Write the page", "Write a title", "The order is closed"].join("\n")
        ])
        // a validation error of a field that is not seen is told once too, though errors has its line
        const validation = {field: "hiddenReason", message: "Cannot be empty", fieldPretty: "Hidden Reason"}
        page.evaluate((error) => {
            told.length = 0
            moqui.handleAjaxError({status: 400, json: moqui.placeFieldErrors(vm.$refs.edit, {errors: moqui.validationErrorText(error), validationErrors: [error]})})
            return true
        }, validation)
        assert.deepEqual(page.evaluate(() => told), ["Cannot be empty (for field Hidden Reason)"])

        page.evaluate(() => { answers.length = 0; sentTold.length = 0; vm.$refs.edit.submitForm(); return true })
        page.waitFor(() => waiting.length === 1)
        page.evaluate(() => { vm.$refs.edit.submitForm(); return true })
        page.waitFor(() => waiting.length === 2)
        page.evaluate(() => { waiting[0]({errors: "First"}); return true })
        page.waitFor(() => answers.length === 1)
        assert.equal(page.evaluate(() => moqui.formsSending.size), 1, "the second has no answer yet")
        page.evaluate(() => { waiting[1]({errors: "Second"}); return true })
        page.waitFor(() => answers.length === 2 && !moqui.formsSending.size)
        assert.deepEqual(page.evaluate(() => answers), [[false, "First"], [false, "Second"]])
        assert.deepEqual(page.evaluate(() => sentTold), [true, true, false])
    },
})

// A browser whose numbers have a decimal point drops a comma from a number input without a word: 1,5 became 15. What is typed after
// a refused comma would still make 15, so the form does not go until the user looks.
feature("a comma typed or pasted in a number input is refused and the user told, and the form held until it is corrected, but where numbers have a decimal comma", {
    expect() {
        const page = browser.newPage({settleAfterAction: false})
        page.allowProblems(/Write the number|is not focusable/)
        page.setContent(`<!doctype html><html><head><link rel="stylesheet" href="/libs/quasar/quasar.prod.css"></head><body><div id="app">
            <m-form ref="edit" action="/edit" :fields-initial="{amount:''}"><button id="save" type="submit">Save</button>
                <div :style="moqui.qvt.helpers.shown('a', kind)"><div :style="{display: open ? '' : 'none'}">
                <m-text-line id="amount" name="amount" label="Amount" type="number" v-model="amount" :disable="off"></m-text-line></div></div></m-form>
            <m-text-line id="words" name="words" label="Words" v-model="words"></m-text-line>
            </div><script src="/libs/vue/vue.global.prod.js"></script><script src="/libs/quasar/quasar.umd.prod.js"></script>
            <script src="/js/MoquiLib.js"></script><script src="/js/WebrootVue.qvt.js"></script><script>
            window.told=[];window.sent=0;window.fetch=()=>{sent++;return new Promise(()=>{});};
            const app=Vue.createApp({data(){return {amount:'',words:'',kind:'a',open:true,off:false,appRootPath:'',moquiSessionToken:'t',loading:0};},
                methods:{getCsrfToken(){},setUrl(){},addNotify(message){told.push(message);}}});
            app.use(Quasar,{plugins:moqui.qvt.quasarPlugins(Quasar)});app.config.globalProperties.moqui=moqui;
            ['m-form','m-text-line'].forEach(name=>app.component(name,moqui.qvt.components[name]));
            window.vm=moqui.webrootVue=app.mount('#app');
            </script></body></html>`)
        page.waitFor(() => window.vm && document.querySelector("#amount"))
        // whether the form would go: by its button, by Enter and by a script, each with the time a form that goes takes
        const goes = (by) => {
            page.evaluate(() => { sent = 0; return true })
            if (by === "button") page.locator("#save").click()
            else if (by === "Enter") page.locator("#amount").press("Enter")
            else page.evaluate(() => { vm.$refs.edit.submitForm(); return true })
            return page.evaluate(() => new Promise((resolve) => setTimeout(() => resolve(sent > 0), 150)))
        }
        const amount = () => page.evaluate(() => document.querySelector("#amount").value)
        const told = () => page.evaluate(() => told.splice(0))
        const words = "Write the number without a comma, and with a point before its decimals, as in 1.5"
        page.locator("#words").click()
        page.keyboard.type("1,5")
        assert.equal(page.evaluate(() => vm.words), "1,5")
        assert.deepEqual(told(), [])
        page.keyboard.press("Control+A")
        page.keyboard.press("Control+C")
        page.locator("#amount").click()
        page.keyboard.type("7.25")
        assert.deepEqual(told(), [])
        page.keyboard.press("Control+V")
        page.waitFor(() => told.length === 1)
        assert.equal(page.evaluate(() => String(vm.amount)), "7.25", "nothing of what was pasted is taken")
        assert.deepEqual(told(), [words])
        page.keyboard.type(",")
        assert.deepEqual(told(), [words])
        assert.equal(page.evaluate(() => String(vm.amount)), "7.25")
        // typed on past the comma
        const typeAnew = (text) => {
            page.locator("#amount").click()
            page.keyboard.press("Control+A")
            page.keyboard.press("Delete")
            page.keyboard.type(text)
        }
        typeAnew("1,5")
        assert.equal(amount(), "15")
        assert.deepEqual(told(), [words])
        assert.deepEqual([goes("button"), goes("Enter"), goes("script")], [false, false, false])
        page.keyboard.press("End")
        page.keyboard.press("Backspace")
        page.keyboard.type(".5")
        assert.equal(amount(), "1.5")
        assert.equal(goes("script"), true, "something was deleted")
        typeAnew("1,234.5")
        assert.equal(amount(), "1234.5")
        assert.equal(goes("script"), true, "a point was typed")
        typeAnew("1,5")
        page.evaluate(async () => { vm.amount = "3"; await Vue.nextTick(); return true })
        assert.equal(goes("script"), true, "the field was set")
        typeAnew("1,5")
        typeAnew("")
        assert.equal(goes("script"), true, "the field was emptied")
        // not by less than all that came after the comma, nor by a step
        typeAnew("1,50")
        page.keyboard.press("End")
        page.keyboard.press("Backspace")
        assert.equal(amount(), "15")
        assert.equal(goes("script"), false, "one of two was deleted")
        page.keyboard.press("End")
        page.keyboard.press("Backspace")
        assert.equal(amount(), "1")
        assert.equal(goes("script"), true, "all after the comma was deleted")
        typeAnew("1,5")
        page.keyboard.press("ArrowUp")
        assert.equal(amount(), "16")
        assert.equal(goes("button"), false, "a step")
        typeAnew(",5")
        assert.equal(goes("script"), false, "a comma first")
        page.keyboard.press("Control+A")
        page.keyboard.type("7")
        assert.equal(amount(), "7")
        assert.equal(goes("script"), true, "typed over")
        // a field that cannot be corrected does not hold its form, until it can be again; one in a closed box does, and is named
        const set = (values) => page.evaluate(async (values) => { Object.assign(vm, values); await Vue.nextTick(); return true }, values)
        typeAnew("1,5")
        told()
        for (const [away, back] of [[{ kind: "b" }, { kind: "a" }], [{ off: true }, { off: false }]]) {
            set(away)
            assert.deepEqual([goes("button"), goes("script")], [true, true])
            set(back)
            assert.deepEqual([goes("button"), goes("script")], [false, false])
        }
        assert.deepEqual(told(), [])
        set({ open: false })
        assert.equal(goes("button"), false)
        assert.deepEqual(told(), ["Amount: " + words])
        assert.equal(goes("script"), false)
        assert.deepEqual(told(), ["Amount: " + words])
        set({ open: true })
        // an input method's text cannot be refused: it is held too, and told once
        typeAnew("1")
        const held = page.evaluate(() => {
            const field = document.querySelector("#amount")
            const composed = (data, value) => {
                field.dispatchEvent(new InputEvent("beforeinput", {data, inputType: "insertCompositionText", bubbles: true, cancelable: false}))
                field.value = value
                field.dispatchEvent(new InputEvent("input", {data, inputType: "insertCompositionText", bubbles: true}))
                return !field.validity.customError
            }
            return [composed("1,", "1"), composed("1,5", "15"), composed("1.5", "1.5")]
        })
        assert.deepEqual(held, [false, false, true])
        assert.deepEqual(told(), [words])
        // the browser is left to read its own where the user writes a decimal comma
        page.evaluate(() => { moqui.decimalSeparator = ","; return true })
        page.keyboard.type(",")
        assert.deepEqual(told(), [])
    },
})
