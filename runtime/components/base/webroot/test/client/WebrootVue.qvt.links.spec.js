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
        const page = browser.newPage()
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
