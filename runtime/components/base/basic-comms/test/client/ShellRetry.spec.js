// The desktop and mobile client's shell when the server does not answer its settings (clientConfig) at start: a saved
// account is never sent to the sign-in for a server that restarts or a lost network. The shell opens with the settings
// and apps it kept for the account (offline) and asks again; a cold start with nothing kept shows Connecting, with
// "Sign in again", and opens when the server answers. Only the server's refusal of the key (401, 403) or the user's
// request opens the sign-in. A stand-in host (window.moquiDesktop) and server (moqui.request).
spec({ server: false, timeout: 60 })

browser.runInPage({
    styles: ["/libs/quasar/quasar.prod.css", "/css/WebrootVue.qvt.css"],
    scripts: ["/libs/vue/vue.runtime.global.prod.js", "/libs/quasar/quasar.umd.prod.js", "/libs/quasar/lang/en-US.umd.prod.js",
        "/js/MoquiLib.js", "/js/MoquiL10n.js", "/js/WebrootChat.js", "/js/WebrootChatExpiry.js", "/js/WebrootExt.js", "/js/WebrootEmoji.js", "/js/WebrootCrypto.js", "/js/WebrootVue.qvt.render.js", "/js/WebrootVue.qvt.js",
        "/files/crates/moqui-desktop/shell/js/bundled-screens.js"],
    test: "/files/component/basic-comms/test/client/pages/ShellRetry.page.js",
    allowPageProblems: true,
})
