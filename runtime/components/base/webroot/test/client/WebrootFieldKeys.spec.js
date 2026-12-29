/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// The screen's keys in the empty field a record page opens in (docs/ui/Qvt-Client.md, Keys; moqui.formFocus and moqui.keymap in
// js/WebrootVue.qvt.js), in a real page.
spec({ server: false, timeout: 60 })

// rest(): what a focus, a blur or a component just drawn does later is done (WebrootVue.qvt.entry)
const REST = "window.rest=async()=>{for(let i=0;i<8;i++)await new Promise(done=>setTimeout(done));return true;};"

// A record page opens with the cursor in an empty field, where the first letter of a word is a key.
feature("a status change by its key asks once, also where a click on its button does not", {
    expect() {
        const page = browser.newPage({viewport: {width: 1200, height: 800}, settleAfterAction: false})
        page.setContent(`<!doctype html><html><head><link rel="stylesheet" href="/libs/quasar/quasar.prod.css"></head><body><div id="app">
            <m-status-bar :bar="{current:{statusId:'Open',label:'Open'},stages:[],transitions:[{toStatusId:'Placed',label:'Place',isNext:true}]}"
                action="/status" title="order 7" :confirm="false" shortcuts="Placed:P"></m-status-bar>
            <m-status-bar :bar="{current:{statusId:'Open',label:'Open'},stages:[],transitions:[{toStatusId:'Closed',label:'Close'}]}"
                action="/status" title="order 7" :confirm="false" shortcuts="Closed:C"></m-status-bar>
            <m-status-bar :bar="{current:{statusId:'Open',label:'Open'},stages:[],transitions:[{toStatusId:'Sent',label:'Send'}]}"
                action="/status" title="order 7" shortcuts="Sent:s"></m-status-bar>
            <m-form id="Entry" action="/addLine" focus-field="productId" :fields-initial="{productId:''}" v-slot="form">
              <m-text-line id="Entry_productId" name="productId" label="Product" v-model="form.fields.productId"></m-text-line></m-form>
            </div><script src="/libs/vue/vue.global.prod.js"></script><script src="/libs/quasar/quasar.umd.prod.js"></script>
            <script src="/js/MoquiLib.js"></script><script src="/js/WebrootVue.qvt.js"></script><script>
            Quasar.QDialog.props.transitionDuration.default=0;${REST}
            window.posted=[];
            window.fetch=async(url,init)=>{posted.push(init.body.get('statusId'));return new Response('{}',{status:200,headers:{'Content-Type':'application/json'}});};
            const app=Vue.createApp({data(){return {appRootPath:'',moquiSessionToken:'t',loading:0,currentPath:'/qapps/app/Order',currentLinkUrl:'/qapps/app/Order',currentParameters:{}};},
                methods:{getCsrfToken(){},addNotify(){},addContainer(){},removeContainer(){}}});
            app.use(Quasar,{plugins:moqui.qvt.quasarPlugins(Quasar)});app.config.globalProperties.moqui=moqui;
            ['m-form','m-text-line','m-status-bar'].forEach(name=>app.component(name,moqui.qvt.components[name]));
            moqui.keymap.screenDoc=document;
            document.addEventListener('keydown',(e)=>moqui.keymap.handle(e));
            window.vm=moqui.webrootVue=app.mount('#app');document.addEventListener('click',moqui.qvt.onConfirmClick,true);
            </script></body></html>`)
        page.waitFor(() => document.activeElement && document.activeElement.id === "Entry_productId")
        const asked = () => page.waitFor(() => document.querySelectorAll(".q-dialog").length === 1 && document.querySelector(".q-dialog").contains(document.activeElement))
        const question = () => page.evaluate(() => document.querySelector(".q-dialog__message, .q-dialog-plugin .q-card__section:nth-child(2)").textContent.trim())
        const answer = (label) => {
            page.evaluate((label) => { Array.from(document.querySelectorAll(".q-dialog button")).find((el) => el.textContent.trim() === label).click(); return true }, label)
            page.waitFor(() => !document.querySelector(".q-dialog"))
            page.evaluate(() => rest())
        }
        const posted = () => page.evaluate(() => posted.join())
        // the word Pump: its P asks, and the Enter after it says no
        page.keyboard.press("Shift+P")
        asked()
        assert.equal(question(), "Place: order 7?")
        page.keyboard.type("ump")
        page.keyboard.press("Enter")
        page.waitFor(() => !document.querySelector(".q-dialog"))
        page.evaluate(() => rest())
        assert.equal(posted(), "")
        page.keyboard.press("Shift+P")
        asked()
        answer("Confirm")
        page.waitFor(() => posted.length === 1)
        // a move whose button asks by itself asks once
        page.evaluate(() => { document.activeElement.blur(); return true })
        page.keyboard.press("s")
        asked()
        assert.equal(question(), "Send: order 7?")
        answer("Confirm")
        page.waitFor(() => posted.length === 2)
        assert.equal(page.evaluate(() => document.querySelectorAll(".q-dialog").length), 0)
        // the mouse
        page.locator('[data-to-status="Closed"]').click()
        page.waitFor(() => posted.length === 3)
        assert.equal(posted(), "Placed,Sent,Closed")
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
