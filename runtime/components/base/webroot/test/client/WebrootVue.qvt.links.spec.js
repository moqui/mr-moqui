// The shell's links, forms and menus where the review of the BOSS apps found framework defects: a new-window target, a
// GET-only options transition, a button menu's keyboard. Offline: pages open at https://moqui.test.
// Run: ./moq test-client webroot --offline --spec WebrootVue.qvt.links
spec({ server: false, timeout: 60 })

// BOSS MNT-UI-001: a screen link with target-window="_blank" (a work order's Instructions, renderMode=html-print) was routed
// inside the shell, so the user saw the shell and the record header and no print view. A link with a target other than
// _self is the browser's: a document (html-print, an export, a saveFilename) opens at its /apps address, the standalone
// document; another screen at its /qapps address. A form to a screen with a target opens its URL in the target as well.
feature("a screen link or form with a new-window target opens outside the shell, a print view at its /apps address", {
    expect() {
        const page = browser.newPage({settleAfterAction: false})
        page.setContent(`<!doctype html><html><head></head><body><div id="app">
                <m-link id="print" href="/apps/mfg/Instructions?workEffortId=W1&renderMode=html-print&lastStandalone=true" target="_blank">Instructions</m-link>
                <m-link id="screen" href="/apps/mfg/Detail?workEffortId=W1" target="_blank">Detail</m-link>
                <m-link id="self" href="/apps/mfg/Detail?workEffortId=W1" target="_self">Here</m-link>
                <m-link id="plain" href="/apps/mfg/Detail?workEffortId=W1">Plain</m-link>
                <m-form-link id="form-print" action="/apps/mfg/Instructions" target="_blank" :fields-initial="{workEffortId:'W1',renderMode:'html-print'}">
                    <button id="form-print-go" type="submit">Print</button></m-form-link>
                <m-form-link id="form-screen" action="/apps/mfg/Detail" target="_blank" :fields-initial="{workEffortId:'W1'}">
                    <button id="form-screen-go" type="submit">Open</button></m-form-link>
            </div><script src="/libs/vue/vue.global.prod.js"></script><script src="/libs/quasar/quasar.umd.prod.js"></script>
            <script src="/js/MoquiLib.js"></script><script src="/js/WebrootVue.qvt.js"></script><script>
            window.routes=[];window.opened=[];window.open=(url,target)=>{opened.push([url,target]);return null;};
            const app=Vue.createApp({data(){return {appRootPath:'',basePath:'/apps',linkBasePath:'/qapps'};},
                methods:{getLinkPath(path){return path.replace(/^\\/apps/,'/qapps');},setUrl(url){routes.push(url);}}});
            app.use(Quasar);['m-link','m-form-link'].forEach(name=>app.component(name,moqui.qvt.components[name]));
            window.vm=moqui.webrootVue=app.mount('#app');
            // the browser's own navigation is not followed: only whether the shell took the click
            window.addEventListener('click',(event)=>{if(event.target.closest('a')){window.lastDefaultPrevented=event.defaultPrevented;event.preventDefault();}});
            </script></body></html>`)
        page.waitFor(() => !!(window.vm && document.querySelector('#form-screen-go')))
        const click = id => page.evaluate(target => {
            window.lastDefaultPrevented = null
            routes.length = 0
            const link = document.getElementById(target)
            link.click()
            return { href: link.getAttribute("href"), target: link.getAttribute("target"), routes: routes.slice(), shellTook: window.lastDefaultPrevented }
        }, id)
        assert.deepEqual(click("print"), { href: "/apps/mfg/Instructions?workEffortId=W1&renderMode=html-print&lastStandalone=true",
            target: "_blank", routes: [], shellTook: false })
        assert.deepEqual(click("screen"), { href: "/qapps/mfg/Detail?workEffortId=W1", target: "_blank", routes: [], shellTook: false })
        assert.deepEqual(click("self"), { href: "/qapps/mfg/Detail?workEffortId=W1", target: "_self", routes: ["/qapps/mfg/Detail?workEffortId=W1"], shellTook: true })
        assert.deepEqual(click("plain"), { href: "/qapps/mfg/Detail?workEffortId=W1", target: null, routes: ["/qapps/mfg/Detail?workEffortId=W1"], shellTook: true })
        page.evaluate(() => { routes.length = 0; return true })
        page.locator("#form-print-go").click()
        page.locator("#form-screen-go").click()
        page.waitFor(() => opened.length === 2)
        assert.deepEqual(page.evaluate(() => ({ opened, routes })), { opened: [
            ["/apps/mfg/Instructions?workEffortId=W1&renderMode=html-print", "_blank"],
            ["/qapps/mfg/Detail?workEffortId=W1", "_blank"]], routes: [] })
    },
})

// A dynamic-options transition declared method="get" answered every drop-down 405, as m-drop-down always posted: the render
// passes options-method="get" for it, and the drop-down then asks with GET, its parameters in the query. Any other
// transition is posted as before.
feature("a drop-down whose options transition is GET-only asks with GET and its parameters in the query", {
    expect() {
        const page = browser.newPage({ settleAfterAction: false })
        page.setContent(`<!doctype html><html><head></head><body><div id="app">
                <m-drop-down id="get-only" name="facilityId" options-url="/apps/mfg/getFacilities" options-method="get" options-load-init
                    :options-parameters="{ownerPartyId:'ORG A'}" v-model="facility"></m-drop-down>
                <m-drop-down id="posted" name="statusId" options-url="/apps/mfg/getStatuses" options-load-init
                    :options-parameters="{statusTypeId:'WE'}" v-model="status"></m-drop-down>
            </div><script src="/libs/vue/vue.global.prod.js"></script><script src="/libs/quasar/quasar.umd.prod.js"></script>
            <script src="/js/MoquiLib.js"></script><script src="/js/WebrootVue.qvt.js"></script><script>
            window.asked=[];
            window.fetch=async(url,init)=>{asked.push({url:String(url),method:init.method,body:init.body?String(init.body):null});
                return new Response(JSON.stringify([{value:'F1',label:'Main'}]),{status:200,headers:{'Content-Type':'application/json'}});};
            const app=Vue.createApp({data(){return {facility:'',status:'',appRootPath:''};}});
            app.use(Quasar);app.component('m-drop-down',moqui.qvt.components['m-drop-down']);
            window.vm=moqui.webrootVue=app.mount('#app');
            </script></body></html>`)
        const of = (path) => page.evaluate((prefix) => asked.filter((item) => item.url.startsWith(prefix)), path)
        page.waitFor(() => !!window.asked && asked.some((item) => item.url.includes("getFacilities")) && asked.some((item) => item.url.includes("getStatuses")))
        // each asks when mounted, and again as Quasar filters its options
        const facilities = of("/apps/mfg/getFacilities")
        facilities.length > 0
        facilities.every((item) => item.method == "GET" && item.body === null && item.url.startsWith("/apps/mfg/getFacilities?ownerPartyId=ORG%20A"))
        const statuses = of("/apps/mfg/getStatuses")
        statuses.length > 0
        statuses.every((item) => item.method == "POST" && item.url == "/apps/mfg/getStatuses" && item.body.startsWith("statusTypeId=WE"))
    },
})

// A form whose transition is declared method="get" put the session's anti-forgery token in its address, where logs and the
// browser's history keep it (OWASP ASVS 14.2.1). The address holds the form's fields and the header the token; a posted form
// sends the token in its body as before.
feature("a form that asks with GET keeps the session's token out of its address", {
    expect() {
        const page = browser.newPage({ settleAfterAction: false })
        page.setContent(`<!doctype html><html><head></head><body><div id="app">
                <m-form id="find" action="/apps/buy/open" method="GET" :fields-initial="{productId:'P 1'}" v-slot="form"><button id="find-go" type="submit">Open</button></m-form>
                <m-form id="save" action="/apps/buy/save" :fields-initial="{productId:'P 1'}" v-slot="form"><button id="save-go" type="submit">Save</button></m-form>
            </div><script src="/libs/vue/vue.global.prod.js"></script><script src="/libs/quasar/quasar.umd.prod.js"></script>
            <script src="/js/MoquiLib.js"></script><script src="/js/WebrootVue.qvt.js"></script><script>
            window.sent=[];
            window.fetch=async(url,init)=>{sent.push({url:String(url),method:init.method,header:init.headers['X-CSRF-Token'],
                body:init.body?Object.fromEntries(init.body.entries()):null});
                return new Response('{}',{status:200,headers:{'Content-Type':'application/json'}});};
            const app=Vue.createApp({data(){return {appRootPath:'',moquiSessionToken:'token-1',loading:0};},methods:{getCsrfToken(){},setUrl(){}}});
            app.use(Quasar);app.component('m-form',moqui.qvt.components['m-form']);
            window.vm=moqui.webrootVue=app.mount('#app');
            </script></body></html>`)
        page.waitFor(() => !!(window.vm && document.querySelector("#save-go")))
        page.locator("#find-go").click()
        page.waitFor(() => sent.length === 1)
        page.locator("#save-go").click()
        page.waitFor(() => sent.length === 2)
        assert.deepEqual(page.evaluate(() => sent), [
            { url: "/apps/buy/open?productId=P+1", method: "GET", header: "token-1", body: null },
            { url: "/apps/buy/save", method: "POST", header: "token-1", body: { productId: "P 1", moquiSessionToken: "token-1" } }])
    },
})

// ACC-UI-041: a record header's More menu (a button-menu) holding a dialog's button showed two "Reopen period" buttons, the
// clickable row (role button, tabindex -1) and the button in it; ArrowDown focused the row and Enter on it opened nothing.
// The rows are plain now, as the qvt renderers write them (ScreenQvt.js buttonMenuMacro): one button per action, the arrow
// keys move between the actions and Enter opens the one with the focus.
feature("a button menu has one entry per action, which the arrow keys reach and Enter opens", {
    expect() {
        const page = browser.newPage({settleAfterAction: false})
        page.setContent(`<!doctype html><html><head></head><body><div id="app">
                <q-btn-dropdown id="more" dense unelevated no-caps toggle-aria-label="More" content-class="m-button-menu" label="More"><q-list>
                    <q-item class="m-button-menu-item"><q-item-section><q-btn id="reopen" dense no-caps label="Reopen period" @click="opened.push('reopen')"></q-btn></q-item-section></q-item>
                    <q-item class="m-button-menu-item"><q-item-section><q-btn id="close" dense no-caps label="Close period" @click="opened.push('close')"></q-btn></q-item-section></q-item>
                    <q-item class="m-button-menu-item"><q-item-section><a id="history" href="/apps/acctg/History" @click.prevent="opened.push('history')">History</a></q-item-section></q-item>
                </q-list></q-btn-dropdown>
            </div><script src="/libs/vue/vue.global.prod.js"></script><script src="/libs/quasar/quasar.umd.prod.js"></script>
            <script src="/js/MoquiLib.js"></script><script src="/js/WebrootVue.qvt.js"></script><script>
            Quasar.QMenu.props.transitionDuration.default=0;
            const app=Vue.createApp({data(){return {opened:[]};}});
            app.use(Quasar);window.vm=app.mount('#app');
            document.addEventListener('keydown',moqui.qvt.onButtonMenuKeydown);
            </script></body></html>`)
        page.waitFor(() => !!(window.vm && document.querySelector("#more")))
        page.getByRole("button", { name: "More" }).click()
        page.waitFor(() => !!document.querySelector(".q-menu.m-button-menu #reopen"))
        // one button of each name: the row is no button of its own
        page.getByRole("button", { name: "Reopen period" }).count() == 1
        page.evaluate(() => document.querySelectorAll(".q-menu [role=button]:not(button)").length) == 0
        // Start on the menu Quasar focused, then send each key to the control the previous key reached.
        page.waitFor(() => document.activeElement.matches(".q-menu.m-button-menu"))
        const focusAfter = key => {
            page.keyboard.press(key)
            return page.evaluate(() => document.activeElement.id)
        }
        focusAfter("ArrowDown") == "reopen"
        ;["ArrowDown", "ArrowDown", "ArrowDown", "ArrowUp", "End", "Home"].map(focusAfter) ==
            ["close", "history", "reopen", "history", "history", "reopen"]
        page.keyboard.press("Enter")
        page.waitFor(() => vm.opened.length > 0)
        page.evaluate(() => vm.opened.slice()) == ["reopen"]
    },
})
