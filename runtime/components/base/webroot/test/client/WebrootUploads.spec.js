/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// Files sent in parts (js/WebrootUploads.js, docs/data/Uploads.md), in the page with Vue and Quasar and a made-up server: the
// store and the card. The services are in the framework's test/Uploads.spec.js.
spec({ server: false, timeout: 60 })

browser.runInPage({
    styles: ["/libs/quasar/quasar.prod.css", "/css/WebrootVue.qvt.css"],
    scripts: ["/libs/vue/vue.global.prod.js", "/libs/quasar/quasar.umd.prod.js", "/js/MoquiLib.js", "/js/WebrootUploads.js", "/libs/vue/compiler-dom.cjs.js", "/files/component/webroot/test/client/pages/settled.js"],
    test: "/files/component/webroot/test/client/pages/WebrootUploads.page.js",
})
