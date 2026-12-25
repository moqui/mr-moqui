// The suite shell, in the page. Was js/WebrootVue.qvt.shell.test.js.
// WebrootVue.qvt.js starts the Vue app only when the page has #moqui-config plus Vue and Quasar. This page has none of those.
spec({ server: false, timeout: 60 })

browser.runInPage({
    scripts: ["/js/MoquiLib.js", "/js/MoquiL10n.js", "/js/WebrootVue.qvt.js"],
    test: "/files/component/webroot/test/client/pages/WebrootVue.qvt.shell.page.js",
})

// The shared palette with the Webroot shell bindings and the real input, dialog and focus stack.
browser.runInPage({
    styles: ["/libs/quasar/quasar.prod.css"],
    scripts: ["/libs/vue/vue.runtime.global.prod.js", "/libs/quasar/quasar.umd.prod.js", "/js/MoquiLib.js", "/js/MoquiL10n.js",
        "/js/WebrootVue.qvt.render.js", "/js/WebrootVue.qvt.js"],
    test: "/files/component/webroot/test/client/pages/WebrootPalette.page.js",
})

// moqui.push.endHere, with a service worker's registration of the test's own
feature("a sign-out ends the browser's push subscription and closes the push notifications it has shown", {
    when() {
        const page = browser.newPage()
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
