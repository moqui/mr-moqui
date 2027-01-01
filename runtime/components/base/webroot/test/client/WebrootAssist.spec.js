// Assist, in the page. Was js/WebrootAssist.test.js.
// Assist loads before WebrootVue.qvt.js so qvt.registerLate still sees components registered later.
spec({ server: false, timeout: 60 })

browser.runInPage({
    scripts: ["/js/MoquiLib.js", "/js/MoquiL10n.js", "/js/WebrootChat.js", "/js/WebrootAssist.js", "/js/WebrootAssistModes.js", "/js/WebrootAssistAuto.js", "/libs/vue/compiler-dom.cjs.js", "/js/WebrootVue.qvt.js", "/libs/marked/marked.umd.min.js"],
    test: "/files/component/webroot/test/client/pages/WebrootAssist.page.js",
})

// Assist undocked (plans/archive/Terminal-Fancy.md §10.5, §10.7): the drawer and the float layer mounted with Vue and
// Quasar.
browser.runInPage({
    styles: ["/libs/quasar/quasar.prod.css", "/css/WebrootVue.qvt.css"],
    scripts: ["/libs/vue/vue.global.prod.js", "/libs/quasar/quasar.umd.prod.js", "/js/MoquiLib.js", "/js/MoquiL10n.js", "/js/WebrootFloats.js", "/js/WebrootAssist.js",
        "/js/WebrootAssistPage.js", "/js/WebrootVue.qvt.js", "/libs/marked/marked.umd.min.js", "/files/component/webroot/test/client/pages/settled.js"],
    test: "/files/component/webroot/test/client/pages/WebrootAssist.float.page.js",
})

// The modes, the plan's card and private conversations (js/WebrootAssistModes.js, js/WebrootAssistPrivate.js), in the drawer mounted with Vue and Quasar.
browser.runInPage({
    styles: ["/libs/quasar/quasar.prod.css", "/css/WebrootVue.qvt.css"],
    scripts: ["/libs/vue/vue.global.prod.js", "/libs/quasar/quasar.umd.prod.js", "/js/MoquiLib.js", "/js/MoquiL10n.js", "/js/WebrootFloats.js", "/js/WebrootAssist.js",
        "/js/WebrootAssistModes.js", "/js/WebrootAssistAuto.js", "/js/WebrootAssistPrivate.js", "/js/WebrootVue.qvt.js", "/libs/marked/marked.umd.min.js", "/files/component/webroot/test/client/pages/settled.js"],
    test: "/files/component/webroot/test/client/pages/WebrootAssistModes.page.js",
})

// Talking with Assist (js/WebrootAssistLive.js), in the drawer mounted with Vue and Quasar.
browser.runInPage({
    styles: ["/libs/quasar/quasar.prod.css", "/css/WebrootVue.qvt.css"],
    scripts: ["/libs/vue/vue.global.prod.js", "/libs/quasar/quasar.umd.prod.js", "/js/MoquiLib.js", "/js/WebrootSpeech.js", "/js/WebrootAssist.js",
        "/js/WebrootAssistLive.js", "/js/WebrootVue.qvt.js", "/libs/marked/marked.umd.min.js", "/files/component/webroot/test/client/pages/settled.js"],
    test: "/files/component/webroot/test/client/pages/WebrootAssistLive.page.js",
})

// The card of an agent's workers (js/WebrootAssistWorkers.js), in the drawer mounted with Vue and Quasar.
browser.runInPage({
    styles: ["/libs/quasar/quasar.prod.css", "/css/WebrootVue.qvt.css"],
    scripts: ["/libs/vue/vue.global.prod.js", "/libs/quasar/quasar.umd.prod.js", "/js/MoquiLib.js", "/js/WebrootAssist.js", "/js/WebrootAssistWorkers.js",
        "/js/WebrootAssistImages.js", "/js/WebrootVue.qvt.js", "/libs/marked/marked.umd.min.js", "/files/component/webroot/test/client/pages/settled.js"],
    test: "/files/component/webroot/test/client/pages/WebrootAssistWorkers.page.js",
})

// From WebrootAssistCanvas.spec.js, merged here to share a spec run.
// The Assist canvas, in the page. Was js/WebrootAssistCanvas.test.js.

browser.runInPage({
    scripts: ["/js/MoquiLib.js", "/js/WebrootAssist.js", "/libs/openui/lang-core.min.js",
        "/files/component/webroot/test/client/pages/WebrootAssistCanvas-module.js", "/js/WebrootAssistCanvas.js"],
    test: "/files/component/webroot/test/client/pages/WebrootAssistCanvas.page.js",
})

// The pictures of a conversation (js/WebrootAssistImages.js), mounted with Vue and Quasar.

browser.runInPage({
    scripts: ["/libs/vue/vue.global.prod.js", "/libs/quasar/quasar.umd.prod.js", "/js/MoquiLib.js", "/js/WebrootAssist.js", "/js/WebrootAssistImages.js"],
    test: "/files/component/webroot/test/client/pages/WebrootAssistImages.page.js",
})

// The Constitution's reading view and reference dialog (js/WebrootConstitution.js): its logic, without Vue.

browser.runInPage({
    scripts: ["/js/MoquiLib.js", "/js/WebrootAssist.js", "/js/WebrootConstitution.js"],
    test: "/files/component/webroot/test/client/pages/WebrootConstitution.page.js",
})
