// The suite shell, in the page. Was js/WebrootVue.qvt.shell.test.js.
// WebrootVue.qvt.js starts the Vue app only when the page has #moqui-config plus Vue and Quasar. This page has none of those.
spec({ server: false, timeout: 60 })

browser.runInPage({
    scripts: ["/js/MoquiLib.js", "/js/MoquiL10n.js", "/js/WebrootExt.js", "/js/WebrootVue.qvt.js"],
    test: "/files/component/webroot/test/client/pages/WebrootVue.qvt.shell.page.js",
})

// The shared palette with the Webroot shell bindings and the real input, dialog and focus stack.
browser.runInPage({
    styles: ["/libs/quasar/quasar.prod.css"],
    scripts: ["/libs/vue/vue.runtime.global.prod.js", "/libs/quasar/quasar.umd.prod.js", "/js/MoquiLib.js", "/js/MoquiL10n.js",
        "/js/WebrootVue.qvt.render.js", "/js/WebrootVue.qvt.js"],
    test: "/files/component/webroot/test/client/pages/WebrootPalette.page.js",
})

// The openers of a file in a host's dialog, as the Files preview has them (m-file-openers), with the real dialogs and menu.
feature("a file's Open with menu closes the dialog it is in, then opens the screen in the shell's dialog or as the page", {
    when() {
        const page = browser.newPage({ settleAfterAction: false })
        page.setContent(`<!doctype html><html><head><link rel="stylesheet" href="/libs/quasar/quasar.prod.css"></head><body><div id="app">
            <m-dialog v-model="preview" title="Preview"><div id="tools"><m-file-openers :source="source" :name="name" label="Open with" @open="note"></m-file-openers></div></m-dialog>
            </div><script src="/libs/vue/vue.global.prod.js"></script><script src="/libs/quasar/quasar.umd.prod.js"></script>
            <script src="/js/MoquiLib.js"></script><script src="/js/MoquiL10n.js"></script><script src="/js/WebrootExt.js"></script>
            <script src="/js/WebrootVue.qvt.js"></script><script>
            Quasar.QDialog.props.transitionDuration.default=0;Quasar.QMenu.props.transitionDuration.default=0;
            const opener=(name,label,dialog)=>({name,label,icon:null,url:"/qapps/Hub/"+name,extensions:["docx"],dialog});
            const app=Vue.createApp({data(){return {preview:true,name:"plan.docx",source:{kind:"drive",driveId:"D1",path:"a/plan.docx"},order:[],
                quickCreateShow:false,quickCreateUrl:"",quickCreateTitle:"",shellData:{apps:[{name:"Hub",providers:{fileOpeners:[opener("page","Make a page",true),
                opener("notes","Open in Notes",false)]}}]},currentAppName:"Hub",basePath:"/apps",linkBasePath:"/qapps"};},
                methods:{note(opener){this.order.push(opener.name);this.preview=false;},setUrl(url){this.order.push(url);},
                    shellLoadPath(url){return url.replace("/qapps/","/apps/");},addContainer(){},labels(){}}});
            app.use(Quasar,{plugins:moqui.qvt.quasarPlugins(Quasar)});app.config.globalProperties.moqui=moqui;
            app.component("m-dialog",moqui.qvt.components["m-dialog"]);app.component("m-file-openers",moqui.qvtComponents["m-file-openers"]);
            app.directive("close-popup",Quasar.ClosePopup);
            window.vm=moqui.webrootVue=app.mount("#app");
            </script></body></html>`)
        const choose = (name) => {
            page.waitFor(() => document.querySelector("#tools .q-btn"))
            page.locator("#tools .q-btn").click()
            page.waitFor(() => document.querySelector("[data-file-opener]"))
            page.locator("[data-file-opener=" + name + "]").click()
            page.waitFor(() => !document.querySelector("#tools"))
        }
        choose("page")
        const dialog = page.waitFor(() => vm.quickCreateShow && { title: vm.quickCreateTitle, url: vm.quickCreateUrl })
        page.evaluate(() => { vm.quickCreateShow = false; vm.preview = true })
        choose("notes")
        const order = page.waitFor(() => vm.order.length === 3 && vm.order.slice())
        page.evaluate(() => { vm.name = "plan.zip"; vm.preview = true })
        const none = page.waitFor(() => document.querySelector("#tools") && { buttons: document.querySelectorAll("#tools .q-btn").length })
        page.close()
        return { dialog, order, none }
    },
    then({ dialog, order, none }) {
        dialog.title == "Make a page"
        dialog.url == "/apps/Hub/page?fileSource=" + encodeURIComponent('{"kind":"drive","driveId":"D1","path":"a/plan.docx"}')
        order == ["page", "notes", "/qapps/Hub/notes?fileSource=" + encodeURIComponent('{"kind":"drive","driveId":"D1","path":"a/plan.docx"}')]
        none.buttons == 0
    },
})

// moqui.push.endHere, with a service worker's registration of the test's own
feature("a sign-out ends the browser's push subscription and closes the push notifications it has shown", {
    when() {
        const page = browser.newPage({ settleAfterAction: false })
        page.setContent(`<!doctype html><html><head><script>
            window.ended = [];
            const note = (tag) => ({ tag, close: () => window.ended.push(tag) });
            Object.defineProperty(navigator, "serviceWorker", { configurable: true, value: { register: async () => ({
                pushManager: { getSubscription: async () => ({ unsubscribe: async () => { window.ended.push("subscription"); } }) },
                getNotifications: async () => [note("room"), note("mail")] }) } });
            </script><script src="/js/MoquiLib.js"></script><script src="/js/WebrootPush.js"></script></head><body></body></html>`)
        page.evaluate(() => { moqui.push.endHere() })
        const ended = page.waitFor(() => window.ended.length === 3 && window.ended.slice().sort().join())
        page.close()
        return { ended }
    },
    then({ ended }) { ended == "mail,room,subscription" },
})

// A page as another user signs in in the browser, with the real form, dialog and watch; the server is a fetch that knows the
// session token of now only, as the real one does, and answers with it.
feature("a page of the user before says so, has its writes refused, and loads anew by itself unless a form is changed or a call is on", {
    when() {
        const page = browser.newPage({ settleAfterAction: false })
        page.allowProblems(/401|request failed/i)
        const open = (setUp) => {
            page.setContent(`<!doctype html><html><head><link rel="stylesheet" href="/libs/quasar/quasar.prod.css"></head><body><div id="app"></div>
                <script src="/libs/vue/vue.global.prod.js"></script><script src="/libs/quasar/quasar.umd.prod.js"></script>
                <script src="/js/MoquiLib.js"></script><script src="/js/WebrootWatch.js"></script><script src="/js/WebrootVue.qvt.js"></script><script>
                Quasar.QDialog.props.transitionDuration.default = 0;
                window.sent = []; window.reloads = 0;
                moqui.reloadPage = () => { window.reloads++; window.noticeFirst = !!document.querySelector(".q-dialog"); };
                window.fetch = async (url, init) => {
                    const token = init.headers["X-CSRF-Token"] || (init.body && init.body.get && init.body.get("moquiSessionToken")) || "";
                    window.sent.push(token);
                    return new Response(JSON.stringify(token === "T2" ? {} : {errors: "Session token is missing or is not valid"}),
                        {status: token === "T2" ? 200 : 401, headers: {"Content-Type": "application/json", "X-CSRF-Token": "T2"}});
                };
                const {methods} = moqui.qvt.rootOptions({basePath: "/apps", linkBasePath: "/qapps", appRootPath: ""});
                const app = Vue.createApp({methods,
                    data: () => ({appRootPath: "", loading: 0, userId: "U1", moquiSessionToken: "T1", ofUserBefore: false, reLoginShow: false, labels: {},
                        sessionTokenBc: null, recordWalk: null}),
                    created() {
                        moqui.webrootVue = this; moqui.sessionToken = "T1";
                        moqui.onSessionToken = (token) => { if (token !== this.moquiSessionToken) this.setSessionToken(token, true); };
                    },
                    template: '<div style="padding-top:300px"><m-form action="/save" :fields-initial="{note: null}" v-slot="form">' +
                        '<input id="note" name="note" v-model="form.fields.note"><button type="submit">Save</button></m-form></div>'});
                app.use(Quasar); Object.entries(moqui.qvt.components).forEach(([name, component]) => app.component(name, component));
                window.vm = app.mount("#app");
                </script></body></html>`)
            page.waitFor(() => window.vm && document.querySelector("#note"))
            if (setUp) setUp()
            page.evaluate(() => {
                vm.receiveBcCsrfToken({data: {token: "T2", userId: "U2"}})
                vm.receiveBcCsrfToken({data: {token: "T2", userId: "U1"}})
            })
            page.waitFor(() => document.querySelector(".q-dialog"))
        }
        const now = () => page.evaluate(() => ({reloads: window.reloads, notices: document.querySelectorAll(".q-dialog").length,
            token: vm.moquiSessionToken + moqui.sessionToken, signIn: vm.reLoginShow, sent: window.sent.join()}))

        open()
        const plain = Object.assign(now(), {noticeFirst: page.evaluate(() => window.noticeFirst)})

        open(() => page.locator("#note").fill("typed"))
        const typed = now()
        // the page behind the notice is still one to act in
        page.getByText("Save", {exact: true}).click()
        page.waitFor(() => window.sent.length === 1)
        page.evaluate(() => moqui.request("/rest/anything", {method: "POST"}).catch((err) => { window.refusedWith = err.status; moqui.handleAjaxError(err) }))
        const refusedWith = page.waitFor(() => window.refusedWith)
        const posted = now()
        page.getByText("Reload Page", {exact: true}).click()
        page.waitFor(() => window.reloads === 1)
        const pressed = now()

        open(() => page.evaluate(() => { moqui.call = {state: {current: null, held: {callSessionId: "C1"}}} }))
        const held = now()
        open(() => page.evaluate(() => { moqui.call = {state: {current: "C1", held: null}} }))
        const inCall = now()
        page.close()
        return {plain, typed, refusedWith, posted, pressed, held, inCall}
    },
    then({plain, typed, refusedWith, posted, pressed, held, inCall}) {
        plain.reloads == 1 && plain.noticeFirst == true && plain.token == ""
        typed.reloads == 0 && typed.notices == 1 && typed.token == ""
        // the form's post and a request have no token, and the one in their answers is not taken
        posted.sent == ","
        refusedWith == 401
        posted.token == "" && posted.signIn == false && posted.notices == 1
        pressed.reloads == 1
        held.reloads == 0 && held.notices == 1
        inCall.reloads == 0 && inCall.notices == 1
    },
})
