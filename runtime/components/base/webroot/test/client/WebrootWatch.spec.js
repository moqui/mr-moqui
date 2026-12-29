/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// Entity Watch in the page (js/WebrootWatch.js, docs/logic/Entity-Watch.md): the real components with a stand-in for the server and
// for the notification socket.
spec({ server: false, timeout: 60 })

browser.runInPage({
    styles: ["/libs/quasar/quasar.prod.css", "/css/WebrootVue.qvt.css"],
    scripts: ["/libs/vue/vue.global.prod.js", "/libs/quasar/quasar.umd.prod.js", "/js/MoquiLib.js", "/js/MoquiL10n.js", "/js/WebrootFloats.js",
        "/js/WebrootWatch.js", "/js/WebrootVue.qvt.js", "/files/component/webroot/test/client/pages/settled.js"],
    test: "/files/component/webroot/test/client/pages/WebrootWatch.page.js",
})
