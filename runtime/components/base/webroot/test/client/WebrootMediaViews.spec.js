/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// m-media-grid and m-media-viewer (js/WebrootMediaViews.js) in the page with Vue and Quasar, over made-up photos: which are in the
// page, a range over months that are not loaded, the focus after the viewer, and a server that is busy.
spec({ server: false, timeout: 60 })

browser.runInPage({
    styles: ["/libs/quasar/quasar.prod.css", "/css/WebrootVue.qvt.css", "/css/WebrootMediaViews.css"],
    scripts: ["/libs/vue/vue.global.prod.js", "/libs/quasar/quasar.umd.prod.js", "/js/MoquiLib.js", "/js/WebrootMediaViews.js", "/libs/vue/compiler-dom.cjs.js", "/files/component/webroot/test/client/pages/settled.js"],
    test: "/files/component/webroot/test/client/pages/WebrootMediaViews.page.js",
})
