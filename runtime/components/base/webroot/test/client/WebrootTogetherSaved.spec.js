/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// What was saved of a form filled in by several people together (js/WebrootTogether.js, docs/logic/Entity-Watch.md): the real components with a stand-in
// for the server's room (moqui-host notws/form.rs, whose own tests are in form_tests.rs).
spec({ server: false, timeout: 60 })

browser.runInPage({
    styles: ["/libs/quasar/quasar.prod.css", "/css/WebrootVue.qvt.css"],
    scripts: ["/libs/vue/vue.global.prod.js", "/libs/quasar/quasar.umd.prod.js", "/js/MoquiLib.js", "/js/MoquiL10n.js", "/js/WebrootFloats.js",
        "/js/WebrootWatch.js", "/js/WebrootTogether.js", "/js/WebrootVue.qvt.js", "/files/component/webroot/test/client/pages/settled.js", "/files/component/webroot/test/client/pages/WebrootTogether.room.js"],
    test: "/files/component/webroot/test/client/pages/WebrootTogetherSaved.page.js",
})
