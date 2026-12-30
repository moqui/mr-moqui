/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// The player of the shell (moqui.media, js/WebrootMediaPlayer.js) in the page with Vue and Quasar, with sounds of a second that the page
// makes: one after the other, the queue, what cannot be played, what is kept for the account, and the bar.
spec({ server: false, timeout: 60 })

browser.runInPage({
    styles: ["/libs/quasar/quasar.prod.css", "/css/WebrootVue.qvt.css"],
    scripts: ["/libs/vue/vue.global.prod.js", "/libs/quasar/quasar.umd.prod.js", "/js/MoquiLib.js", "/js/WebrootVue.qvt.js", "/files/component/webroot/test/client/pages/settled.js", "/files/component/webroot/test/client/pages/mediaPlayer.js"],
    test: "/files/component/webroot/test/client/pages/WebrootMediaPlayer.page.js",
})
