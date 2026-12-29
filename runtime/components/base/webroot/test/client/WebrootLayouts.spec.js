/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
// A named layout applied to a different window. The test supplies that window's actual available tools.
spec({ server: false, timeout: 60 })
browser.runInPage({
    styles: ["/libs/quasar/quasar.prod.css"],
    scripts: ["/libs/vue/vue.global.prod.js", "/libs/quasar/quasar.umd.prod.js", "/js/MoquiLib.js", "/js/WebrootFloats.js", "/js/WebrootLayouts.js"],
    test: "/files/component/webroot/test/client/pages/WebrootLayouts.page.js"
})
