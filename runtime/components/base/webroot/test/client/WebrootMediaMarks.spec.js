/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// The marks and notes of a person in a book or an audiobook (moqui.mediaMarks, js/WebrootMediaMarks.js), against a server made in the page that takes them by the rule of
// save#MediaBookmark: what is typed is there until the server has that very text, whatever goes wrong between.
spec({ server: false, timeout: 30 })

browser.runInPage({
    scripts: ["/libs/vue/vue.global.prod.js", "/js/MoquiLib.js", "/js/WebrootMediaMarks.js"],
    test: "/files/component/webroot/test/client/pages/WebrootMediaMarks.page.js",
})
