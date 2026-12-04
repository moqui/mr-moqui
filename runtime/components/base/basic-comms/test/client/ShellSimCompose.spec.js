// A compose from the phone (Android's sms: and smsto: links, the phone APK; Chat?simTo=&simText=) in the bundled shell with
// a stand-in host (window.moquiDesktop) whose SIM texts list one thread: a compose to its number opens that thread with
// its messages and the text in the composer; two composes in a row to numbers with no thread (both on sim:new) each put
// their own text in the composer (the second kept the first's, seen on the emulator).
spec({ server: false, timeout: 60 })

browser.runInPage({
    styles: ["/libs/quasar/quasar.prod.css", "/css/WebrootVue.qvt.css"],
    scripts: ["/libs/vue/vue.runtime.global.prod.js", "/libs/quasar/quasar.umd.prod.js", "/libs/quasar/lang/en-US.umd.prod.js",
        "/js/MoquiLib.js", "/js/MoquiL10n.js", "/js/WebrootChat.js", "/js/WebrootChatExpiry.js", "/js/WebrootExt.js", "/js/WebrootEmoji.js", "/js/WebrootCrypto.js", "/js/WebrootVue.qvt.render.js", "/js/WebrootVue.qvt.js",
        "/files/crates/moqui-desktop/shell/js/bundled-screens.js"],
    test: "/files/component/basic-comms/test/client/pages/ShellSimCompose.page.js",
})
