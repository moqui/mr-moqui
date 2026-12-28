// The record pass fixes of MR Upgrade in a real page (plans/archive/MR-Upgrade-Framework.md, Fixes from the record passes): the keys of
// dialogs and of a status bar, _openDialog, a box's memory, focus-field and a keep-open dialog's fresh form.
spec({ server: false, timeout: 60 })

// In a page, rest(): what a focus, a blur or a component just drawn does later is done. Each of those is a timer of no time that starts the
// next, three at most, so eight in a row come after them on a busy machine too.
const REST = "window.rest=async()=>{for(let i=0;i<8;i++)await new Promise(done=>setTimeout(done));return true;};"
// and hold: while it is set an answer waits for release(), which is there once the request is.
const HOLD = "window.hold=false;window.release=null;window.answered=async()=>{if(hold)await new Promise(done=>{window.release=()=>{window.release=null;done();return true;};});};"

// MR Upgrade, fixes from the record passes (plans/archive/MR-Upgrade-Framework.md): in a real page the keys of a dynamic-dialog, of a
// container-dialog in a section of a tab panel and of a status-bar's buttons open them as their clicks do; a capital key is the
// character typed (Shift, or Caps Lock, or a key event of "B" alone), so Caps Lock's b is not the small b's; _openDialog in the
// screen's query opens the dialog it names as it is made; a box with an id opens as the user left it on that screen.
feature("the dialogs' and a status bar's keys open them, a capital by the character typed, _openDialog opens one, a box remembers, a .qvue list is a grid", {
    expect() {
        const page = browser.newPage({viewport: {width: 1200, height: 800}, settleAfterAction: false})
        // the dynamic dialog's screen is not served here
        page.allowProblems(/404/)
        page.setContent(`<!doctype html><html><head><link rel="stylesheet" href="/libs/quasar/quasar.prod.css"></head><body><div id="app">
            <div class="row items-center q-gutter-xs">
              <m-dynamic-dialog id="CloseDialog" url="/close" button-text="Close" shortcut="x"></m-dynamic-dialog>
              <m-container-dialog id="LowDialog" button-text="Low" shortcut="b"><div id="low-body">low</div></m-container-dialog>
              <m-status-bar :bar="{current:{statusId:'Open',label:'Open'},stages:[],transitions:[{toStatusId:'Approved',label:'Approve',isNext:true}]}"
                action="/status" shortcuts="Approved:a, Nope:"></m-status-bar>
            </div>
            <q-tab-panels v-model="tab"><q-tab-panel name="one"><div class="section">
              <m-container-dialog id="BuyingProfileDialog" button-text="Buying profile" shortcut="B"><div id="bp-body">profile</div></m-container-dialog>
            </div></q-tab-panel></q-tab-panels>
            <m-container-dialog v-if="asked" id="ReviewDialog" button-text="Review"><div id="review-body">review</div></m-container-dialog>
            <m-container-box v-if="boxes" id="MoreBox" title="More" :initial-open="false"><div id="more-body">more</div></m-container-box>
            <m-container-box v-if="boxes" id="KeyBox" memory-key="s1abc" title="Key" :initial-open="false"><div id="key-body">key</div></m-container-box>
            <m-form-list name="Lines" :rows="[{a:'one'},{a:'two'}]" skip-form selection header-form>
              <template v-slot:[hf]><input name="a"></template>
              <template v-slot:header><div class="th">A</div><div>B</div></template>
              <template v-slot:row="{fields}"><div class="td">{{fields.a}}</div><div>x</div></template>
            </m-form-list>
            <m-form-list name="Plain" :rows="[{a:'one'},{a:'two'}]" skip-form>
              <template v-slot:row="{fields}"><div class="td">{{fields.a}}</div></template>
            </m-form-list>
            </div><script src="/libs/vue/vue.global.prod.js"></script><script src="/libs/quasar/quasar.umd.prod.js"></script>
            <script src="/js/MoquiLib.js"></script><script src="/js/WebrootVue.qvt.js"></script><script>
            Quasar.QDialog.props.transitionDuration.default=0;${REST}
            window.posted=[];
            window.fetch=async(url,init)=>{ if(String(url)==='/status'){posted.push(Object.fromEntries(init.body.entries()));return new Response('{}',{status:200,headers:{'Content-Type':'application/json'}});} return new Response('',{status:404}); };
            localStorage.removeItem('moqui.boxOpen');
            const app=Vue.createApp({data(){return {appRootPath:'',moquiSessionToken:'t',loading:0,tab:'one',asked:false,boxes:true,hf:'headerForm',currentPath:'/qapps/app/Supplier',
                currentParameters:{}};},methods:{getCsrfToken(){},addNotify(){},addContainer(){},removeContainer(){}}});
            app.use(Quasar,{plugins:moqui.qvt.quasarPlugins(Quasar)});app.config.globalProperties.moqui=moqui;
            ['m-form','m-dialog','m-container-dialog','m-dynamic-dialog','m-status-bar','m-container-box','m-form-list','m-form-link','m-form-paginate','m-form-go-page'].forEach(name=>app.component(name,moqui.qvt.components[name]));
            moqui.keymap.screenDoc=document;
            document.addEventListener('keydown',(e)=>moqui.keymap.handle(e));
            window.vm=moqui.webrootVue=app.mount('#app');
            </script></body></html>`)
        page.waitFor(() => !!(window.vm && document.querySelector('[data-shortcut="a"]')))
        assert.deepEqual(page.evaluate(() => moqui.keymap.screenBindings().map((binding) => binding.keys + "=" + binding.label)),
            ["x=Close", "b=Low", "a=Approve", "Shift+b=Buying profile"])
        const dialogs = () => page.evaluate(() => document.querySelectorAll('.q-dialog').length)
        const escape = () => { page.keyboard.press("Escape"); page.waitFor(() => !document.querySelector('.q-dialog')) }
        page.keyboard.press("x")
        page.waitFor(() => !!document.querySelector('.q-dialog'))
        escape()
        // Shift+b, and a key event of B alone (Caps Lock, an automation's), are B; Shift with Caps Lock is b
        page.keyboard.press("Shift+B")
        page.waitFor(() => !!document.getElementById('bp-body'))
        escape()
        page.evaluate(() => { document.dispatchEvent(new KeyboardEvent('keydown', { key: 'B', bubbles: true, cancelable: true })); return true })
        page.waitFor(() => !!document.getElementById('bp-body'))
        escape()
        // under Caps Lock the letter and the Shift key decide, so Caps Lock changes no key: B typed is b, and a g chord is g
        page.evaluate(() => { document.dispatchEvent(new KeyboardEvent('keydown', { key: 'B', modifierCapsLock: true, bubbles: true, cancelable: true })); return true })
        page.waitFor(() => !!document.getElementById('low-body'))
        assert.equal(page.evaluate(() => !!document.getElementById('bp-body')), false)
        escape()
        page.evaluate(() => {
            window.chords = [];
            moqui.keymap.registerScope("global", [{ keys: "g o", label: "Orders", run: () => { chords.push("g o"); } }]);
            ["G", "O"].forEach((key) => document.dispatchEvent(new KeyboardEvent('keydown', { key, modifierCapsLock: true, bubbles: true, cancelable: true })));
            return true;
        })
        assert.deepEqual(page.evaluate(() => chords), ["g o"])
        assert.equal(dialogs(), 0)
        // the status bar's button: its key presses it, which posts the status
        page.keyboard.press("a")
        page.waitFor(() => posted.length === 1)
        assert.equal(page.evaluate(() => posted[0].statusId), "Approved")
        // _openDialog in the screen's query opens the dialog it names as it is made
        page.evaluate(() => { vm.currentParameters = { _openDialog: 'ReviewDialog' }; vm.asked = true; return true })
        page.waitFor(() => !!document.getElementById('review-body'))
        // the page's URL keeps the parameter (taking it out made the screen load again and closed the dialog: MarketingSendWalk);
        // the screen loading again while the dialog is open makes it anew, open
        assert.equal(page.evaluate(() => vm.currentParameters._openDialog), 'ReviewDialog')
        page.evaluate(() => { vm.asked = false; return true })
        page.waitFor(() => !document.querySelector('[data-dialog-id="ReviewDialog"]'))
        page.evaluate(() => { vm.asked = true; return true })
        page.waitFor(() => !!document.getElementById('review-body'))
        escape()
        page.evaluate(() => { vm.asked = false; return true })
        page.waitFor(() => !document.querySelector('[data-dialog-id="ReviewDialog"]'))
        page.evaluate(() => { vm.asked = true; return true })
        page.waitFor(() => !!document.querySelector('[data-dialog-id="ReviewDialog"]'))
        page.evaluate(() => rest())
        assert.equal(dialogs(), 0, "a reload after closing does not open it again")
        // the next URL (setUrl) asking for it again opens it again
        page.evaluate(() => { moqui.openedDialogs.clear(); vm.asked = false; return true })
        page.waitFor(() => !document.querySelector('[data-dialog-id="ReviewDialog"]'))
        page.evaluate(() => { vm.asked = true; return true })
        page.waitFor(() => !!document.getElementById('review-body'))
        escape()
        // a box opens as the user left it on this screen
        assert.equal(page.evaluate(() => !!document.querySelector('#more-body') && document.querySelector('#more-body').offsetParent !== null), false)
        page.evaluate(() => { document.querySelector('#MoreBox .m-box-toggle').click(); return true })
        page.evaluate(() => { vm.boxes = false; return true })
        page.waitFor(() => !document.getElementById('MoreBox'))
        page.evaluate(() => { vm.boxes = true; return true })
        page.waitFor(() => !!document.getElementById('more-body') && document.getElementById('more-body').offsetParent !== null)
        assert.equal(page.evaluate(() => moqui.boxMemory.get('/qapps/app/Supplier', 'MoreBox')), true)
        // a box with a memory-key (the screen that holds it) is remembered by it, not by the page's path
        page.evaluate(() => { moqui.boxMemory.set('s1abc', 'KeyBox', true); vm.boxes = false; return true })
        page.waitFor(() => !document.getElementById('KeyBox'))
        page.evaluate(() => { vm.boxes = true; return true })
        page.waitFor(() => !!document.getElementById('key-body') && document.getElementById('key-body').offsetParent !== null)
        page.evaluate(() => { document.querySelector('#KeyBox .m-box-toggle').click(); return true })
        assert.equal(page.evaluate(() => moqui.boxMemory.get('s1abc', 'KeyBox')), false)
        assert.equal(page.evaluate(() => moqui.boxMemory.get('/qapps/app/Supplier', 'KeyBox')), null)
        // a .qvue's list (m-form-list) is a grid as the macros' are: its own parts and the slots' cells by their roles, its header
        // find form before the grid; with selection the checked rows are aria-selected and the keys' row aria-current, else the
        // keys' row is aria-selected, as the focus moves
        const grid = (id) => page.evaluate((id) => {
            const table = document.getElementById(id + '_table');
            const roles = (list) => list.map((el) => el.getAttribute('role')).join(',');
            const rows = Array.from(table.querySelectorAll('.tbody > [role="row"]'));
            const attr = (name) => rows.map((row) => row.getAttribute(name)).join(',');
            return { grid: table.getAttribute('role'), multi: table.getAttribute('aria-multiselectable'), groups: roles(Array.from(table.children)),
                head: roles(Array.from(table.querySelectorAll('.thead > [role="row"] > *'))), form: !!table.querySelector('form'),
                cells: rows.map((row) => roles(Array.from(row.children))), selected: attr('aria-selected'), current: attr('aria-current') };
        }, id)
        assert.deepEqual(grid('Lines'), { grid: 'grid', multi: 'true', groups: 'rowgroup,rowgroup', head: 'columnheader,columnheader,columnheader',
            form: false, cells: ['gridcell,gridcell,gridcell', 'gridcell,gridcell,gridcell'], selected: 'false,false', current: 'true,' })
        assert.equal(page.evaluate(() => !!document.querySelector('form input[name="a"]')), true)
        page.evaluate(() => { document.querySelector('#Lines_table .tbody .tr').focus(); return true })
        page.keyboard.press("ArrowDown")
        page.waitFor(() => document.activeElement === document.querySelectorAll('#Lines_table .tbody .tr')[1])
        // Space checks the row, which keeps the focus (the check box's own Space would uncheck it again)
        page.keyboard.press("Space")
        page.waitFor(() => document.querySelectorAll('#Lines_table .tbody .tr')[1].getAttribute('aria-selected') === 'true')
        assert.deepEqual([grid('Lines').selected, grid('Lines').current], ['false,true', ',true'])
        assert.equal(page.evaluate(() => document.activeElement === document.querySelectorAll('#Lines_table .tbody .tr')[1]), true)
        assert.deepEqual([grid('Plain').multi, grid('Plain').selected, grid('Plain').current], [null, 'true,false', ','])
        page.evaluate(() => { document.querySelector('#Plain_table .tbody .tr').focus(); return true })
        page.keyboard.press("ArrowDown")
        page.waitFor(() => document.activeElement === document.querySelectorAll('#Plain_table .tbody .tr')[1])
        assert.equal(grid('Plain').selected, 'false,true')
    },
})

// The entry row and a keep-open dialog (plans/archive/MR-Upgrade-Framework.md): a form's focus-field naming a drop-down focuses its search
// input (its name is on a hidden input), without scrolling the page to a form below the first screen, and left untouched it shows
// no Required; after a submit the screen answered with itself, the form drawn again takes the cursor and another form's
// focus-field does not; a keep-open dialog's form starts again with no Required shown on its emptied fields.
feature("focus-field reaches a drop-down and comes back to the submitted form only, and a kept-open form starts clean", {
    expect() {
        const page = browser.newPage({viewport: {width: 1200, height: 800}, settleAfterAction: false})
        page.setContent(`<!doctype html><html><head><link rel="stylesheet" href="/libs/quasar/quasar.prod.css"></head><body><div id="app">
            <div v-if="shown" :key="round">
              <m-form id="NoteForm" action="/note" focus-field="note" :fields-initial="{note:''}" v-slot="form">
                <m-text-line id="NoteForm_note" name="note" label="Note" required v-model="form.fields.note"></m-text-line></m-form>
              <div id="lines" style="height:1600px"></div>
              <m-form id="EntryRow" action="/add" focus-field="productId" :fields-initial="{productId:''}" v-slot="form">
                <m-drop-down id="EntryRow_productId" name="productId" label="Product" required v-model="form.fields.productId"
                    :options="[{value:'W1',label:'Widget'}]"></m-drop-down></m-form>
            </div>
            <m-form v-if="solo" id="Solo" action="/solo" focus-field="code" :fields-initial="{code:''}" v-slot="form">
              <m-text-line id="Solo_code" name="code" label="Code" required v-model="form.fields.code"></m-text-line></m-form>
            <m-container-dialog id="AddLineDialog" button-text="Add line" keep-open keep-values="partyId" :open-dialog="true">
              <m-form id="AddLine" action="/line" :fields-initial="{partyId:'',productId:''}" v-slot="form">
                <m-text-line id="AddLine_partyId" name="partyId" label="Party" v-model="form.fields.partyId"></m-text-line>
                <m-text-line id="AddLine_productId" name="productId" label="Product" required v-model="form.fields.productId"></m-text-line>
                <q-btn id="AddLine_add" type="submit" label="Add"></q-btn></m-form>
            </m-container-dialog>
            </div><script src="/libs/vue/vue.global.prod.js"></script><script src="/libs/quasar/quasar.umd.prod.js"></script>
            <script src="/js/MoquiLib.js"></script><script src="/js/WebrootVue.qvt.js"></script><script>
            Quasar.QDialog.props.transitionDuration.default=0;${REST}
            window.fetch=async()=>new Response(JSON.stringify({messageInfos:['Added']}),{status:200,headers:{'Content-Type':'application/json'}});
            const app=Vue.createApp({data(){return {appRootPath:'',moquiSessionToken:'t',loading:0,shown:false,solo:false,round:0,currentLinkUrl:'/qapps/app/Order',currentParameters:{}};},
                methods:{getCsrfToken(){},addNotify(){},addContainer(){},removeContainer(){},reloadSubscreens(){},hideContainer(){},reloadContainer(){}}});
            app.use(Quasar,{plugins:moqui.qvt.quasarPlugins(Quasar)});app.config.globalProperties.moqui=moqui;
            ['m-form','m-dialog','m-container-dialog','m-text-line','m-drop-down'].forEach(name=>app.component(name,moqui.qvt.components[name]));
            window.vm=moqui.webrootVue=app.mount('#app');
            </script></body></html>`)
        // the keep-open dialog: a save starts its form again with the Required field empty and not marked
        page.waitFor(() => !!document.getElementById('AddLine_productId'))
        page.locator('#AddLine_partyId').fill('P1')
        page.locator('#AddLine_productId').fill('W1')
        page.locator('#AddLine_add').click()
        page.waitFor(() => document.getElementById('AddLine_productId').value === '' && document.activeElement && document.activeElement.id)
        page.evaluate(() => rest())
        assert.equal(page.evaluate(() => document.querySelectorAll('.q-dialog .q-field--error').length), 0, "no Required on the fresh form")
        assert.equal(page.evaluate(() => document.getElementById('AddLine_partyId').value), 'P1')
        page.keyboard.press("Escape")
        page.waitFor(() => !document.querySelector('.q-dialog'))
        // a screen gone to: the forms focus their field as they are drawn (the last drawn has it); a drop-down's search input.
        // The entry row is below the first screen (an order's lines): the page is not scrolled to it, so the header stays in view
        page.evaluate(() => { moqui.formFocus.navigate(); vm.shown = true; return true })
        page.waitFor(() => !!document.getElementById('EntryRow_productId'))
        assert.equal(page.evaluate(() => document.activeElement.id), 'EntryRow_productId')
        page.evaluate(() => rest())
        assert.equal(page.evaluate(() => Math.round(document.scrollingElement.scrollTop)), 0, "the page stays at its top")
        // the cursor leaving it untouched shows no Required (Quasar validates a field on its first blur)
        page.evaluate(() => { document.activeElement.blur(); return rest() })
        // (NoteForm's required note had the cursor first, and lost it to the entry row drawn after it)
        assert.equal(page.evaluate(() => document.querySelectorAll('#NoteForm .q-field--error, #EntryRow .q-field--error').length), 0,
            "no Required on a field the user never typed in")
        // EntryRow submitted, the screen answered with itself: EntryRow drawn again takes the cursor, NoteForm does not, and
        // the page goes to it (the user is typing lines there)
        page.evaluate(() => { document.getElementById('NoteForm_note').focus(); return true })
        page.evaluate(() => { moqui.formFocus.submit({ $refs: { qForm: { $el: document.getElementById('EntryRow') } } }); moqui.formFocus.reload(); vm.round++; return true })
        page.waitFor(() => document.activeElement && document.activeElement.id === 'EntryRow_productId')
        assert.ok(page.evaluate(() => document.scrollingElement.scrollTop) > 0, "scrolled to the row submitted")
        // another reload of the same screen draws the forms again and takes no focus
        page.evaluate(() => { document.activeElement.blur(); moqui.formFocus.reload(); vm.round++; return true })
        page.evaluate(() => rest())
        assert.equal(page.evaluate(() => document.activeElement === document.body), true)
        // Enter in a field the form focused submits it, whose Required stays when the cursor then leaves
        page.evaluate(() => { moqui.formFocus.navigate(); vm.solo = true; return true })
        page.waitFor(() => document.activeElement && document.activeElement.id === 'Solo_code')
        page.keyboard.press("Enter")
        page.waitFor(() => !!document.querySelector('#Solo .q-field--error'))
        page.evaluate(() => { document.activeElement.blur(); return rest() })
        assert.equal(page.evaluate(() => document.querySelectorAll('#Solo .q-field--error').length), 1, "the submit's Required stays")
    },
})

// A form-list's add row and focus-field (plans/archive/MR-Upgrade-Framework.md, Round 2): the add row's form (refocus-field) takes no focus as
// the page is drawn and takes the cursor back after its own save; a text field a focus-field put the cursor in as the page was drawn
// lets the screen's keys act while it is empty and untouched, and types them once the user has typed or clicked in it.
feature("an add row comes back to its field after its save, and the screen's keys act in an untouched empty focus field", {
    expect() {
        const page = browser.newPage({viewport: {width: 1200, height: 800}, settleAfterAction: false})
        page.setContent(`<!doctype html><html><head><link rel="stylesheet" href="/libs/quasar/quasar.prod.css"></head><body><div id="app">
            <div v-if="shown" :key="round">
              <q-btn id="hold" data-shortcut="h" label="Hold" @click="held++"></q-btn>
              <m-form id="Head" action="/head" focus-field="note" :fields-initial="{note:''}" v-slot="form">
                <m-text-line id="Head_note" name="note" label="Note" v-model="form.fields.note"></m-text-line></m-form>
              <m-form id="Lines_last" action="/addLine" refocus-field="quantity" :fields-initial="{productId:'',quantity:''}" v-slot="form">
                <m-text-line id="Lines_last_productId" name="productId" label="Product" v-model="form.fields.productId"></m-text-line>
                <m-text-line id="Lines_last_quantity" name="quantity" label="Qty" v-model="form.fields.quantity"></m-text-line></m-form>
              <m-form id="Counts_last" action="/addLine" refocus-field="*" :fields-initial="{lineId:'NEW',quantity:''}" v-slot="form">
                <m-text-line id="Counts_last_quantity" name="quantity" label="Qty" v-model="form.fields.quantity"></m-text-line></m-form>
            </div>
            <div v-if="listShown" :key="'l' + round" class="table"><div class="tbody">
              <q-btn id="hold2" data-shortcut="h" label="Hold" @click="held++"></q-btn>
              <m-form id="Entry_last" action="/addLine" focus-field="productId" :fields-initial="{productId:''}" v-slot="form">
                <m-text-line id="Entry_last_productId" name="productId" label="Product" v-model="form.fields.productId"></m-text-line></m-form>
            </div></div>
            </div><script src="/libs/vue/vue.global.prod.js"></script><script src="/libs/quasar/quasar.umd.prod.js"></script>
            <script src="/js/MoquiLib.js"></script><script src="/js/WebrootVue.qvt.js"></script><script>
            const app=Vue.createApp({data(){return {appRootPath:'',moquiSessionToken:'t',loading:0,shown:false,listShown:false,round:0,held:0,currentLinkUrl:'/qapps/app/Order',currentParameters:{}};},
                methods:{getCsrfToken(){},addNotify(){},addContainer(){},removeContainer(){},reloadSubscreens(){},hideContainer(){},reloadContainer(){}}});
            app.use(Quasar,{plugins:moqui.qvt.quasarPlugins(Quasar)});app.config.globalProperties.moqui=moqui;
            ['m-form','m-text-line'].forEach(name=>app.component(name,moqui.qvt.components[name]));
            moqui.keymap.screenDoc=document;
            document.addEventListener('keydown',(e)=>moqui.keymap.handle(e));
            window.vm=moqui.webrootVue=app.mount('#app');
            </script></body></html>`)
        const active = () => page.evaluate(() => document.activeElement && document.activeElement.id)
        // a screen gone to: the head's focus-field has the cursor, the add rows do not take it
        page.evaluate(() => { moqui.formFocus.navigate(); vm.shown = true; return true })
        page.waitFor(() => document.activeElement && document.activeElement.id === 'Head_note')
        // empty and untouched: h is the screen's Hold, and nothing is typed
        page.keyboard.press("h")
        page.waitFor(() => vm.held === 1)
        assert.equal(page.evaluate(() => document.getElementById('Head_note').value), '')
        // typed in: the field is the user's, h is typed
        page.keyboard.type("xh")
        assert.equal(page.evaluate(() => document.getElementById('Head_note').value), 'xh')
        assert.equal(page.evaluate(() => vm.held), 1)
        // emptied again it stays the user's
        page.evaluate(() => { const el = document.getElementById('Head_note'); el.value = ''; el.dispatchEvent(new Event('input')); return true })
        page.keyboard.press("h")
        assert.equal(page.evaluate(() => vm.held), 1)
        // drawn again for another screen, then clicked: the user's too
        page.evaluate(() => { moqui.formFocus.navigate(); vm.round++; return true })
        page.waitFor(() => document.activeElement && document.activeElement.id === 'Head_note' && document.activeElement.value === '')
        page.locator('#Head_note').click()
        page.keyboard.press("h")
        assert.equal(page.evaluate(() => vm.held), 1)
        // the add row saved, the screen answered with itself: its quantity takes the cursor, the head's field does not
        page.evaluate(() => { moqui.formFocus.submit({ $refs: { qForm: { $el: document.getElementById('Lines_last') } } }); moqui.formFocus.reload(); vm.round++; return true })
        page.waitFor(() => document.activeElement && document.activeElement.id === 'Lines_last_quantity')
        // and the field the cursor came back to is not the screen keys' (an entry loop types its next line)
        page.keyboard.press("h")
        assert.equal(page.evaluate(() => vm.held), 1)
        // an add row with no field of the list's focus-field (*): its first field
        page.evaluate(() => { moqui.formFocus.submit({ $refs: { qForm: { $el: document.getElementById('Counts_last') } } }); moqui.formFocus.reload(); vm.round++; return true })
        page.waitFor(() => document.activeElement && document.activeElement.id === 'Counts_last_quantity')
        assert.equal(active(), 'Counts_last_quantity')
        // an entry list's add row with the list's focus-field has the cursor as the page is drawn, and types its first letter
        // (a screen key there would take the "a" of "apple")
        page.evaluate(() => { moqui.formFocus.navigate(); vm.shown = false; vm.listShown = true; vm.round++; return true })
        page.waitFor(() => document.activeElement && document.activeElement.id === 'Entry_last_productId')
        const before = page.evaluate(() => vm.held)
        page.keyboard.press("h")
        assert.equal(page.evaluate(() => document.getElementById('Entry_last_productId').value), 'h')
        assert.equal(page.evaluate(() => vm.held), before)
    },
})

// The field a focus-field put the cursor in keeps the screen's keys when a dialog or menu had the cursor in between, so an order is
// held and released by keys alone; not when the user went elsewhere, typed in it, or the dialog gives the cursor to another control.
feature("the screen's keys act in the untouched focus field again after a dialog, also when the page is drawn again under it, and not after the user has gone elsewhere", {
    expect() {
        const page = browser.newPage({viewport: {width: 1200, height: 800}, settleAfterAction: false})
        page.setContent(`<!doctype html><html><head><link rel="stylesheet" href="/libs/quasar/quasar.prod.css"></head><body><div id="app">
            <div v-if="shown" :key="round" id="Page">
              <q-btn id="release" data-shortcut="r" label="Release" @click="released++"></q-btn>
              <m-container-dialog id="HoldDialog" button-text="Hold" shortcut="h"><m-form id="Hold" action="/hold" :fields-initial="{reason:''}" v-slot="form">
                <m-text-line id="Hold_reason" name="reason" label="Reason" v-model="form.fields.reason"></m-text-line></m-form></m-container-dialog>
              <q-btn id="more" data-shortcut="m" label="More"><q-menu id="MoreMenu"><q-list><q-item clickable v-close-popup id="item"><q-item-section>One</q-item-section></q-item></q-list></q-menu></q-btn>
              <m-form v-if="pick" id="Pick" action="/addLine" focus-field="itemId" :fields-initial="{itemId:''}" v-slot="form">
                <m-drop-down id="Pick_itemId" name="itemId" label="Item" v-model="form.fields.itemId" allow-empty :options="[{value:'A',label:'Apple'},{value:'B',label:'Bolt'}]"></m-drop-down></m-form>
              <m-form v-else id="Entry" action="/addLine" focus-field="productId" :fields-initial="{productId:'',quantity:''}" v-slot="form">
                <m-text-line id="Entry_productId" name="productId" label="Product" v-model="form.fields.productId" :rules="[val=>!!val||'Required']"></m-text-line>
                <m-text-line id="Entry_quantity" name="quantity" label="Qty" v-model="form.fields.quantity"></m-text-line></m-form>
            </div>
            </div><script src="/libs/vue/vue.global.prod.js"></script><script src="/libs/quasar/quasar.umd.prod.js"></script>
            <script src="/js/MoquiLib.js"></script><script src="/js/WebrootWatch.js"></script><script src="/js/WebrootVue.qvt.js"></script><script>
            ${REST}
            // how long a dialog or menu takes to close (one property object for both)
            window.closes=0;Quasar.QDialog.props.transitionDuration.default=()=>closes;
            const app=Vue.createApp({data(){return {appRootPath:'',moquiSessionToken:'t',loading:0,shown:false,pick:false,round:0,released:0,currentLinkUrl:'/qapps/app/Order',currentParameters:{},activeSubscreens:[],activeContainers:{}};},
                methods:{getCsrfToken(){},addNotify(){},addContainer(){},removeContainer(){},reloadSubscreens(){},hideContainer(){},reloadContainer(){}}});
            app.use(Quasar,{plugins:moqui.qvt.quasarPlugins(Quasar)});app.config.globalProperties.moqui=moqui;
            ['m-form','m-text-line','m-drop-down','m-dialog','m-container-dialog'].forEach(name=>app.component(name,moqui.qvt.components[name]));
            moqui.keymap.screenDoc=document;moqui.formFocus.MS=3000;
            document.addEventListener('keydown',(e)=>moqui.keymap.handle(e));
            window.vm=moqui.webrootVue=app.mount('#app');
            </script></body></html>`)
        const at = (id) => page.waitFor((id) => document.activeElement && document.activeElement.id === id, { arg: id })
        const closed = () => { page.waitFor(() => !document.querySelector(".q-dialog, .q-menu")); page.evaluate(() => rest()) }
        const hold = () => { page.keyboard.press("h"); at("Hold_reason") }
        // r is Release, and nothing is typed in the field
        const releases = (n) => { page.keyboard.press("r"); page.waitFor((n) => vm.released === n, { arg: n }); assert.equal(page.evaluate(() => document.getElementById("Entry_productId").value), "") }
        // r is typed in the field
        const types = (n) => { page.keyboard.press("r"); page.waitFor(() => document.getElementById("Entry_productId").value === "r"); assert.equal(page.evaluate(() => vm.released), n) }
        const fresh = () => { page.evaluate(() => { document.activeElement.blur(); moqui.formFocus.navigate(); vm.shown = true; vm.round++; return true }); at("Entry_productId"); page.evaluate(() => rest()) }
        // a dialog closed with Escape, and again; the field left empty for it shows no error
        fresh()
        for (const n of [1, 2]) {
            hold()
            page.keyboard.type("r")
            page.keyboard.press("Escape")
            closed()
            at("Entry_productId")
            releases(n)
        }
        hold()
        page.evaluate(() => rest())
        assert.equal(page.evaluate(() => document.querySelectorAll("#Entry .q-field--error").length), 0)
        page.keyboard.press("Escape")
        closed()
        // a menu
        page.keyboard.press("m")
        page.waitFor(() => !!document.querySelector(".q-menu") && !!document.activeElement.closest(".q-menu"))
        page.keyboard.press("Escape")
        closed()
        at("Entry_productId")
        releases(3)
        // the page is drawn again under the dialog, as a save does without update-in-place: the field in its place
        hold()
        page.evaluate(() => { const el = document.getElementById("Entry_productId"); moqui.formFocus.reload(); moqui.focusBack.keep(el); vm.round++; return true })
        closed()
        at("Entry_productId")
        releases(4)
        // the dialog is closed first, then the page comes
        hold()
        page.keyboard.press("Escape")
        closed()
        at("Entry_productId")
        page.evaluate(() => { moqui.formFocus.reload(); moqui.focusBack.keep(document.activeElement); return new Promise((done) => setTimeout(() => { document.activeElement.old = true; vm.round++; done(true) }, 250)) })
        page.waitFor(() => document.activeElement.id === "Entry_productId" && !document.activeElement.old)
        page.evaluate(() => rest())
        releases(5)
        // Shift+Tab past the dialog's first control: the dialog keeps the cursor
        hold()
        page.keyboard.press("Shift+Tab")
        page.keyboard.press("Shift+Tab")
        page.evaluate(() => rest())
        assert.equal(page.evaluate(() => document.activeElement.closest(".q-dialog") ? "in" : document.activeElement.outerHTML.slice(0, 200)), "in")
        page.keyboard.press("Escape")
        closed()
        at("Entry_productId")
        releases(6)
        // a key while the dialog still closes
        page.evaluate(() => { window.closes = 600; return true })
        fresh()
        hold()
        page.evaluate(() => new Promise((done) => setTimeout(() => done(true), 650)))
        page.keyboard.press("Escape")
        at("Entry_productId")
        assert.equal(page.evaluate(() => !!document.querySelector(".q-dialog")), true)
        releases(7)
        page.evaluate(() => { window.closes = 0; return true })
        closed()
        // a drop-down with a choice is not empty, though its input is
        page.evaluate(() => { document.activeElement.blur(); moqui.formFocus.navigate(); vm.pick = true; vm.round++; return true })
        page.waitFor(() => document.activeElement && !!document.activeElement.closest("#Pick"))
        page.evaluate(() => rest())
        page.keyboard.press("r")
        page.waitFor(() => vm.released === 8)
        page.keyboard.press("ArrowDown")
        page.waitFor(() => document.querySelectorAll(".q-menu .q-item").length > 1)
        page.evaluate(() => { Array.from(document.querySelectorAll(".q-menu .q-item")).find((el) => el.textContent.includes("Bolt")).setAttribute("id", "bolt"); return true })
        page.locator("#bolt").click()
        page.waitFor(() => !document.querySelector(".q-menu") && document.querySelector("#Pick").innerText.includes("Bolt") && !!document.activeElement.closest("#Pick"))
        page.evaluate(() => rest())
        page.keyboard.press("r")
        page.evaluate(() => rest())
        assert.equal(page.evaluate(() => vm.released), 8)
        page.evaluate(() => { vm.pick = false; vm.released = 4; return true })
        fresh()
        // the user went to another field: back in this one by Tab or a click, it types, also after a dialog
        page.keyboard.press("Tab")
        at("Entry_quantity")
        page.keyboard.press("Shift+Tab")
        at("Entry_productId")
        types(4)
        fresh()
        hold()
        page.keyboard.press("Escape")
        closed()
        at("Entry_productId")
        page.locator("#Entry_productId").click()
        types(4)
        // typed in and emptied before the dialog: the user's
        fresh()
        page.keyboard.type("x")
        page.keyboard.press("Backspace")
        page.evaluate(() => { document.querySelector("[data-dialog-id=HoldDialog] button, button[data-dialog-id=HoldDialog]").click(); return true })
        at("Hold_reason")
        page.keyboard.press("Escape")
        closed()
        at("Entry_productId")
        types(4)
    },
})

// A refused save (m-form focusRefused): the cursor is in the field to be corrected, with its text
// selected, so what is typed or scanned next takes its place; a user who has gone elsewhere stays there.
feature("after a refusal the cursor is in the field with the error, else in the focus-field, and what is typed takes its place", {
    expect() {
        const page = browser.newPage({viewport: {width: 1200, height: 800}, settleAfterAction: false})
        page.allowProblems(/warning (No|request failed)/)
        page.setContent(`<!doctype html><html><head><link rel="stylesheet" href="/libs/quasar/quasar.prod.css"></head><body>
            <div id="app"><button id="Elsewhere">Elsewhere</button>
              <m-form id="Count" action="/count" focus-field="quantity" :fields-initial="{quantity:'',reason:'r'}" v-slot="form">
                <m-text-line id="Count_quantity" name="quantity" label="Counted" v-model="form.fields.quantity"></m-text-line>
                <m-text-line id="Count_reason" name="reason" label="Reason" v-model="form.fields.reason"></m-text-line>
                <q-btn id="Count_enter" type="submit" label="Enter"></q-btn></m-form>
              <m-form id="Plain" action="/plain" :fields-initial="{note:'n',reason:'r'}" v-slot="form">
                <m-text-line id="Plain_note" name="note" label="Note" v-model="form.fields.note"></m-text-line>
                <m-text-line id="Plain_reason" name="reason" label="Reason" v-model="form.fields.reason"></m-text-line>
                <q-btn id="Plain_enter" type="submit" label="Enter"></q-btn></m-form></div>
            <script src="/libs/vue/vue.global.prod.js"></script><script src="/libs/quasar/quasar.umd.prod.js"></script>
            <script src="/js/MoquiLib.js"></script><script src="/js/WebrootVue.qvt.js"></script><script>
            window.refusal={status:400,body:{errors:['No']}};
            ${HOLD}window.fetch=async()=>{await answered();
                return new Response(JSON.stringify(refusal.body),{status:refusal.status,headers:{'Content-Type':'application/json'}});};
            const app=Vue.createApp({data(){return {appRootPath:'',moquiSessionToken:'t',loading:0,currentLinkUrl:'/qapps/app/Count',currentParameters:{}};},
                methods:{getCsrfToken(){},addNotify(){},addContainer(){},removeContainer(){},reloadSubscreens(){},hideContainer(){},reloadContainer(){}}});
            app.use(Quasar,{plugins:moqui.qvt.quasarPlugins(Quasar)});app.config.globalProperties.moqui=moqui;
            ['m-form','m-text-line'].forEach(name=>app.component(name,moqui.qvt.components[name]));
            window.vm=moqui.webrootVue=app.mount('#app');
            </script></body></html>`)
        const active = () => page.evaluate(() => document.activeElement && document.activeElement.id)
        const value = (id) => page.evaluate((of) => document.getElementById(of).value, id)
        page.waitFor(() => document.activeElement && document.activeElement.id === 'Count_quantity')
        page.keyboard.type("-3")
        page.evaluate(() => { hold = true; return true })
        page.keyboard.press("Enter")
        page.waitFor(() => !!release)
        page.evaluate(() => { hold = false; return release() })
        page.waitFor(() => document.activeElement && document.activeElement.id === 'Count_quantity' && !moqui.formsSending.size)
        page.keyboard.type("7")
        assert.equal(value('Count_quantity'), '7')
        // another field has the error, in an answer that is no 400
        page.evaluate(() => { window.refusal = {status: 200, body: {validationErrors: [{field: 'reason', message: 'Give another'}], errors: ['Give another']}}; return true })
        page.keyboard.press("Enter")
        page.waitFor(() => document.activeElement && document.activeElement.id === 'Count_reason')
        // the field with the error of a form that has no focus-field
        page.locator('#Plain_note').click()
        page.keyboard.press("Enter")
        page.waitFor(() => document.activeElement && document.activeElement.id === 'Plain_reason')
        // gone elsewhere while it was sent
        page.locator('#Count_quantity').click()
        page.evaluate(() => { hold = true; return true })
        page.keyboard.press("Enter")
        page.waitFor(() => !!release)
        page.evaluate(() => { document.getElementById('Elsewhere').focus(); return release() })
        page.waitFor(() => moqui.formsSending.size === 0)
        assert.equal(active(), 'Elsewhere')
    },
})


// The focus of a dialog as its opening ends (m-dialog.onShow), a transition after it shows: on its first field, or the default focus of
// the first form that has one, unless the user has gone to another field, or to a popup of one, meanwhile.
feature("a dialog that has opened leaves the focus where the user put it, else gives it to its first field", {
    when() {
        const page = browser.newPage({viewport: {width: 1200, height: 800}, settleAfterAction: false})
        page.setContent(`<!doctype html><html><head><link rel="stylesheet" href="/libs/quasar/quasar.prod.css"></head><body>
            <div id="app"><m-container-dialog id="Work" button-text="Work"><m-form id="WorkForm" action="/save" v-slot="form">
                <m-text-line name="team" label="Team" v-model="form.fields.team"></m-text-line>
                <m-text-line name="people" label="People" v-model="form.fields.people"></m-text-line>
                <q-btn label="Pick"><q-menu><input id="Picked"></q-menu></q-btn></m-form></m-container-dialog>
              <m-container-dialog id="Both" button-text="Both">
                <m-form id="First" action="/save" focus-field="b" v-slot="form"><m-text-line name="a" label="A" v-model="form.fields.a"></m-text-line>
                  <m-text-line name="b" label="B" v-model="form.fields.b"></m-text-line></m-form>
                <m-form id="Second" action="/save" focus-field="c" v-slot="form"><m-text-line name="c" label="C" v-model="form.fields.c"></m-text-line></m-form>
              </m-container-dialog></div>
            <script src="/libs/vue/vue.global.prod.js"></script><script src="/libs/quasar/quasar.umd.prod.js"></script>
            <script src="/js/MoquiLib.js"></script><script src="/js/WebrootVue.qvt.js"></script><script>
            Quasar.QDialog.props.transitionDuration.default=120;
            const app=Vue.createApp({data(){return {appRootPath:'',moquiSessionToken:'t',loading:0,currentLinkUrl:'/qapps/app/Work',currentParameters:{}};},
                methods:{getCsrfToken(){},addNotify(){},addContainer(){},removeContainer(){}}});
            app.use(Quasar,{plugins:moqui.qvt.quasarPlugins(Quasar)});app.config.globalProperties.moqui=moqui;
            ['m-form','m-text-line','m-dialog','m-container-dialog'].forEach(name=>app.component(name,moqui.qvt.components[name]));
            window.vm=moqui.webrootVue=app.mount('#app');
            window.named=text=>Array.from(document.querySelectorAll('button')).find(el=>el.querySelector('.block')?.textContent.trim()===text);
            window.opened=()=>!!document.querySelector('.m-dialog-drag');
            window.at=()=>document.activeElement.name||document.activeElement.id;
            </script></body></html>`)
        // opens a dialog, does what the user does while it opens, and gives where the focus is once it has
        const opened = (label, meanwhile) => {
            page.evaluate(label => { const button = named(label); button.focus(); button.click(); return true }, label)
            const early = meanwhile ? meanwhile() : null
            page.waitFor(() => opened())
            const at = page.evaluate(() => new Promise(resolve => setTimeout(() => resolve([window.at(), ...Array.from(document.querySelectorAll(".q-dialog input")).map(el => el.value)].join()), 0)))
            if (page.evaluate(() => !!document.querySelector(".q-menu"))) {
                page.keyboard.press("Escape")
                page.waitFor(() => !document.querySelector(".q-menu"))
            }
            page.keyboard.press("Escape")
            page.waitFor(() => !document.querySelector(".q-dialog"))
            return {early, at}
        }
        const goTo = find => page.evaluate(find => new Promise(resolve => {
            const look = () => {
                const el = document.querySelector(find)
                if (!el) return setTimeout(look, 5)
                el.focus()
                resolve(!opened())
            }
            look()
        }), find)
        return {
            untouched: opened("Work"),
            other: opened("Work", () => { const early = goTo('.q-dialog [name="people"]'); page.keyboard.type("Ada"); return early }),
            popup: opened("Work", () => {
                page.waitFor(() => !!named("Pick"))
                page.evaluate(() => { named("Pick").click(); return true })
                return goTo("#Picked")
            }),
            both: opened("Both")
        }
    },
    then({untouched, other, popup, both}) {
        untouched.at == "team,,"
        // before the opening had ended
        other == {early: true, at: "people,,Ada"}
        popup.early == true && popup.at.startsWith("Picked")
        both.at == "b,,,"
    }
})

// background-submit (m-form submit-stay): an answer that is the form's screen again loads nothing, what was sent is what the form goes
// on from, and what was typed while it was on its way is still an edit; a dialog around the form closes. A refusal and an answer that
// is another screen are as for any form. A form with a submit-reload-id has that container loaded and not the page.
feature("a background submit leaves the page as it is, and its form goes on from what it sent", {
    when() {
        const page = browser.newPage({viewport: {width: 1200, height: 800}, settleAfterAction: false})
        // the refused save's
        page.allowProblems(/warning Too long/)
        page.setContent(`<!doctype html><html><head><link rel="stylesheet" href="/libs/quasar/quasar.prod.css"></head><body><div id="app">
              <m-form v-for="kind in ['stay','plain','part']" :key="kind" :ref="kind" :id="kind" :action="'/' + kind" :submit-stay="kind === 'stay'" :submit-reload-id="kind === 'part' ? 'Part' : undefined"
                  :fields-initial="{size:'10',lastRead:'x'}" v-slot="form"><m-text-line name="size" label="Size" v-model="form.fields.size"></m-text-line>
                <q-btn type="submit" :label="'Save ' + kind"></q-btn></m-form>
              <m-container-dialog id="NoteDialog" button-text="Note"><m-form id="Note" action="/note" submit-stay v-slot="form">
                <q-btn type="submit" label="Send it"></q-btn></m-form></m-container-dialog></div>
            <script src="/libs/vue/vue.global.prod.js"></script><script src="/libs/quasar/quasar.umd.prod.js"></script>
            <script src="/js/MoquiLib.js"></script><script src="/js/WebrootVue.qvt.js"></script><script>
            Quasar.QDialog.props.transitionDuration.default=0;
            window.sent=[];window.went=[];
            ${HOLD}window.fetch=async(url,init)=>{ sent.push(String(url)+' '+init.body.get('size')); await answered();
                if(vm.refuse)return new Response('{"errors":["Too long"]}',{status:400,headers:{'Content-Type':'application/json'}});
                return new Response(JSON.stringify(vm.answer),{status:200,headers:{'Content-Type':'application/json'}}); };
            const app=Vue.createApp({data(){return {appRootPath:'',moquiSessionToken:'t',loading:0,refuse:false,
                answer:{screenUrl:'/qapps/app/Settings',screenAgain:true},currentLinkUrl:'/qapps/app/Settings',currentParameters:{}};},
                methods:{getCsrfToken(){},addNotify(){},addContainer(){},removeContainer(){},reloadSubscreens(){went.push('page');},
                    reloadContainer(id){went.push(id);},setUrl(url){went.push(url);}}});
            app.use(Quasar,{plugins:moqui.qvt.quasarPlugins(Quasar)});app.config.globalProperties.moqui=moqui;
            ['m-form','m-text-line','m-dialog','m-container-dialog'].forEach(name=>app.component(name,moqui.qvt.components[name]));
            window.vm=moqui.webrootVue=app.mount('#app');
            window.named=(text)=>Array.from(document.querySelectorAll('button')).find(el=>(el.querySelector('.block')||el).textContent.trim()===text);
            window.stay=()=>{const form=vm.$refs.stay[0];return form.fields.size+','+form.fieldsOriginal.size+','+form.hasFieldsChanged;};
            </script></body></html>`)
        const click = (text) => page.evaluate((text) => { named(text).click(); return true }, text)
        const type = (kind, size) => page.evaluate(([kind, size]) => { vm.$refs[kind][0].fields.size = size; return true }, [kind, size])
        const count = (n) => page.waitFor((n) => sent.length === n && vm.loading === 0, {arg: n})
        type("stay", "20")
        page.evaluate(() => { hold = true; return true })
        click("Save stay")
        page.waitFor(() => !!release)
        // typed while the save is on its way
        type("stay", "25")
        page.evaluate(() => { hold = false; return release() })
        count(1)
        page.waitFor(() => !named("Save stay").disabled)
        const first = page.evaluate(() => stay())
        // again at once, from what the form has now
        click("Save stay")
        count(2)
        page.waitFor(() => !vm.$refs.stay[0].hasFieldsChanged)
        const second = page.evaluate(() => stay())
        const stayed = page.evaluate(() => went.join())
        // refused: the edit stays an edit
        type("stay", "30")
        page.evaluate(() => { vm.refuse = true; return true })
        page.waitFor(() => !named("Save stay").disabled)
        click("Save stay")
        count(3)
        page.waitFor(() => !named("Save stay").disabled)
        const refused = page.evaluate(() => stay())
        page.evaluate(() => { vm.refuse = false; return true })
        // in a dialog, which closes
        click("Note")
        page.waitFor(() => !!named("Send it"))
        click("Send it")
        page.waitFor(() => !document.querySelector('.q-dialog'))
        const afterDialog = page.evaluate(() => went.join())
        // the container of a submit-reload-id alone
        click("Save part")
        page.waitFor(() => went.length === 1)
        // the page for a form without either, and another screen with it
        click("Save plain")
        page.waitFor(() => went.length === 2)
        page.evaluate(() => { vm.answer = {screenUrl: '/qapps/app/Made'}; return true })
        click("Save stay")
        page.waitFor(() => went.length === 3)
        return {first, second, stayed, refused, afterDialog, sent: page.evaluate(() => sent.slice(0, 3).join()), went: page.evaluate(() => went.join())}
    },
    then({first, second, stayed, refused, afterDialog, sent, went}) {
        first == "25,20,true"
        second == "25,25,false"
        stayed == ""
        refused == "30,25,true"
        afterDialog == ""
        sent == "/stay 20,/stay 25,/stay 30"
        went == "Part,/qapps/app/Settings,/qapps/app/Made"
    }
})

// Where the keyboard is after a save (focusBack): the page drawn again has the focus on the control that opened the dialog, or on the
// button pressed; one that went with the save leaves it to the control in its place; a refused save has it on its button again, and
// in the dialog until then; a user who has gone elsewhere stays there.
feature("a save that draws its page again gives the keyboard back to where the user was, and a dialog keeps it while it saves", {
    expect() {
        const page = browser.newPage({viewport: {width: 1200, height: 800}, settleAfterAction: false})
        // the refused save's
        page.allowProblems(/warning No/)
        page.setContent(`<!doctype html><html><head><link rel="stylesheet" href="/libs/quasar/quasar.prod.css"></head><body>
            <div id="app"><a href="#top">Top</a><button id="Elsewhere">Elsewhere</button><q-btn-dropdown label="Kinds"><input id="Kind"></q-btn-dropdown><div id="Lines" :key="round">
              <div v-for="row in rows" :key="row"><m-container-dialog :id="'Edit_' + row" button-text="Edit">
                  <m-form :id="'EditForm_' + row" action="/save" :fields-initial="{name:row}" v-slot="form"><m-text-line name="name" label="Name" v-model="form.fields.name"></m-text-line>
                    <q-btn type="submit" label="Save"></q-btn></m-form></m-container-dialog>
                <m-form :id="'Remove_' + row" :action="'/remove/' + row"><q-btn type="submit" label="Remove"></q-btn></m-form></div>
              <q-btn-dropdown label="More"><m-container-dialog id="MoveDialog" button-text="Move"><m-form id="Move" action="/save">
                <q-btn type="submit" label="Move it"></q-btn></m-form></m-container-dialog></q-btn-dropdown>
              <m-container-dialog v-if="!late" id="AddDialog" button-text="Add" keep-open><m-form id="AddForm" action="/add" v-slot="form"><m-text-line name="line" label="Line" v-model="form.fields.line"></m-text-line>
                <q-btn type="submit" label="Add it"></q-btn></m-form></m-container-dialog>
              <m-form v-if="open" id="Complete" action="/complete"><q-btn type="submit" label="Complete"></q-btn></m-form><q-btn label="Last"></q-btn>
              <m-form v-for="(line, n) in lines" :key="'Line' + n" :id="'Line_' + n" action="/line" :fields-initial="{text:line}" v-slot="form"><m-text-line name="text" label="Text" v-model="form.fields.text"></m-text-line>
                <q-btn type="submit" :label="line ? 'Keep' : 'Add line'"></q-btn></m-form></div></div>
            <script src="/libs/vue/vue.global.prod.js"></script><script src="/libs/quasar/quasar.umd.prod.js"></script>
            <script src="/js/MoquiLib.js"></script><script src="/js/WebrootVue.qvt.js"></script><script>
            Quasar.QDialog.props.transitionDuration.default=0;
            // the page is drawn a little after its answer, and the dialog that stays open when the spec says so (vm.late)
            moqui.focusBack.LOOK=10;
            ${HOLD}window.fetch=async(url)=>{ url=String(url); await answered();
                if(vm.refuse)return new Response('{"errors":["No"]}',{status:400,headers:{'Content-Type':'application/json'}});
                window.saved=url;
                return new Response(JSON.stringify(vm.answer),{status:200,headers:{'Content-Type':'application/json'}}); };
            const app=Vue.createApp({data(){return {appRootPath:'',moquiSessionToken:'t',loading:0,round:0,rows:['a','b','c'],lines:['x',''],open:true,refuse:false,late:false,
                answer:{screenUrl:'/qapps/app/Order',screenAgain:true},currentLinkUrl:'/qapps/app/Order?orderId=A&tab=lines',currentParameters:{}};},
                methods:{getCsrfToken(){},addNotify(){},addContainer(){},removeContainer(){},reloadSubscreens(){setTimeout(()=>{this.round++;this.late=true;},20);},
                    setUrl(url){if(url===this.currentLinkUrl)moqui.formFocus.reload();else moqui.formFocus.navigate();setTimeout(()=>{this.rows=this.rows.filter(row=>saved!=='/remove/'+row);if(saved==='/complete')this.open=false;if(saved==='/line'){if(this.lines[0]==='x')this.lines.splice(-1,0,'y');else this.lines[0]='';}this.round++;},20);}}});
            app.use(Quasar,{plugins:moqui.qvt.quasarPlugins(Quasar)});app.config.globalProperties.moqui=moqui;
            ['m-form','m-text-line','m-dialog','m-container-dialog'].forEach(name=>app.component(name,moqui.qvt.components[name]));
            window.vm=moqui.webrootVue=app.mount('#app');
            window.named=(text,nth=0)=>Array.from(document.querySelectorAll('button')).filter(el=>(el.querySelector('.block')||el).textContent.trim()===text)[nth];
            window.at=(text,nth=0)=>document.activeElement===named(text,nth);
            </script></body></html>`)
        const press = (text, nth) => { page.evaluate(([text, nth]) => { named(text, nth).focus(); return true }, [text, nth || 0]); page.keyboard.press("Enter") }
        const drawnAgain = (round) => page.waitFor((round) => vm.round === round, {arg: round})
        // what is pressed is sent, and answered when done has been done
        const saving = (press, done) => {
            page.evaluate(() => { hold = true; return true })
            press()
            page.waitFor(() => !!release)
            done()
            page.evaluate(() => { hold = false; return release() })
        }
        // a dialog's save: the dialog has the focus while it saves, then the button of its row that opened it
        press("Edit", 1)
        page.waitFor(() => document.activeElement.name === 'name')
        saving(() => press("Save"), () => {
            page.waitFor(() => named("Save").disabled && document.activeElement !== named("Save"))
            page.keyboard.press("Tab")
            assert.equal(page.evaluate(() => !!document.activeElement.closest('.q-dialog')), true, "Tab stays in the dialog that saves")
        })
        drawnAgain(1)
        page.waitFor(() => at("Edit", 1))
        // a refused one: on its button again, in the dialog that stays
        page.evaluate(() => { vm.refuse = true; return true })
        press("Edit", 1)
        page.waitFor(() => document.activeElement.name === 'name')
        saving(() => press("Save"), () => page.waitFor(() => named("Save").disabled))
        page.waitFor(() => at("Save") && !named("Save").disabled)
        page.keyboard.press("Escape")
        page.waitFor(() => !document.querySelector('.q-dialog') && at("Edit", 1))
        page.evaluate(() => { vm.refuse = false; return true })
        // an item of a menu: the menu's button, whose label is another now, so it is the one in its place
        page.evaluate(() => { moqui.focusBack.LATE = 100; return true })
        press("More")
        page.waitFor(() => !!named("Move"))
        press("Move")
        page.waitFor(() => !!named("Move it"))
        press("Move it")
        drawnAgain(2)
        page.waitFor(() => at("More"))
        // a row taken away: the same button of the row now there; a button that is there no more: the one in its place
        press("Remove", 1)
        drawnAgain(3)
        page.waitFor(() => at("Remove", 1) && document.activeElement.form.id === 'Remove_c')
        press("Complete")
        drawnAgain(4)
        page.waitFor(() => at("Last"))
        page.evaluate(() => { moqui.focusBack.LATE = 1000; return true })
        // the user went on while it saved
        saving(() => press("Remove", 0), () => page.evaluate(() => { document.getElementById("Elsewhere").focus(); return true }))
        drawnAgain(5)
        // looked for no more
        page.waitFor(() => moqui.focusBack.now === null)
        assert.equal(page.evaluate(() => at("Elsewhere")), true)
        // a dialog that is a screen of its own answers with a way back: the address shown, or what of it names the record
        const saved = (screenUrl, round) => {
            page.evaluate((screenUrl) => { vm.answer = {screenUrl}; return true }, screenUrl)
            press("Edit")
            page.waitFor(() => document.activeElement.name === 'name')
            press("Save")
            drawnAgain(round)
        }
        saved("/qapps/app/Order?orderId=A&tab=lines", 6)
        page.waitFor(() => at("Edit"))
        page.evaluate(() => { document.activeElement.blur(); return true })
        saved("/qapps/app/Order?orderId=A", 7)
        page.waitFor(() => at("Edit"))
        // another record's page is another page
        saved("/qapps/app/Order?orderId=B", 8)
        assert.equal(page.evaluate(() => moqui.focusBack.now), null)
        // a dialog that stays open for the next one, closed after the page was drawn again: its button, as it is now, and not that
        // of the dialog saved just before (the page draws this one last)
        saved("/qapps/app/Order?orderId=A", 9)
        page.waitFor(() => at("Edit"))
        press("Add")
        page.waitFor(() => document.activeElement.name === 'line')
        press("Add it")
        drawnAgain(10)
        page.waitFor(() => !document.querySelector('.q-dialog') && !named("Add"))
        page.evaluate(() => { vm.late = false; return true })
        page.waitFor(() => document.activeElement.name === 'line')
        page.keyboard.press("Escape")
        page.waitFor(() => !document.querySelector('.q-dialog') && at("Add"))
        // it is looked for every 10 ms: ten times more
        page.evaluate(() => new Promise((resolve) => setTimeout(() => resolve(true), 100)))
        assert.equal(page.evaluate(() => at("Add")), true)
        // a page that loads again and draws the button late: it is looked for some times, and no other takes its place so soon
        page.evaluate(() => { moqui.focusBack.reload(); vm.reloadSubscreens(); return true })
        drawnAgain(11)
        assert.equal(page.evaluate(() => new Promise((resolve) => setTimeout(() => resolve(document.activeElement === document.body && !!moqui.focusBack.now), 50))), true)
        page.evaluate(() => { vm.late = false; return true })
        page.waitFor(() => at("Add"))
        // it is drawn once more under a menu opened since: the cursor stays in the menu
        page.evaluate(() => { named("Kinds").click(); return true })
        page.waitFor(() => { const kind = document.getElementById("Kind"); if (kind) kind.focus(); return document.activeElement === kind })
        page.evaluate(() => new Promise((resolve) => { vm.round++; setTimeout(() => resolve(true), 50) }))
        assert.deepEqual(page.evaluate(() => [document.activeElement.id, !!moqui.focusBack.now]), ['Kind', true])
        // an add row that is a row like the others: the line it added is in its place, and it is the next, its first field to type in
        page.evaluate(() => { vm.answer = {screenUrl: '/qapps/app/Order', screenAgain: true}; return true })
        page.keyboard.press("Escape")
        page.waitFor(() => !document.getElementById("Kind"))
        press("Add line")
        drawnAgain(13)
        page.waitFor(() => document.activeElement.name === 'text' && document.activeElement.form.id === 'Line_2')
        // a record's row that has no such button after its save: not the next record, whose button is like it
        page.evaluate(() => { vm.lines = ['first', 'second']; return true })
        page.waitFor(() => !document.getElementById('Line_2'))
        press("Keep")
        drawnAgain(14)
        page.waitFor(() => at("Add line") && document.activeElement.form.id === 'Line_0')
    },
})
