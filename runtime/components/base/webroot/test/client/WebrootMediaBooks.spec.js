/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// The player of the shell (moqui.media, js/WebrootMediaPlayer.js) with books, in the page with Vue and Quasar and sounds that the page makes: parts and
// chapters, the sleep timer and every way that a pause comes, places and bookmarks, and music that is set aside for a book or a film.
spec({ server: false, timeout: 60 })

browser.runInPage({
    styles: ["/libs/quasar/quasar.prod.css", "/css/WebrootVue.qvt.css"],
    scripts: ["/libs/vue/vue.global.prod.js", "/libs/quasar/quasar.umd.prod.js", "/js/MoquiLib.js", "/js/WebrootVue.qvt.js", "/files/component/webroot/test/client/pages/settled.js", "/files/component/webroot/test/client/pages/mediaPlayer.js"],
    test: "/files/component/webroot/test/client/pages/WebrootMediaBooks.page.js",
})
