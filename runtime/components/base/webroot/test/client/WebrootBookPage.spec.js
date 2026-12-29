/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// A page of a book in its frame (js/WebrootBookPage.js), alone: without the policy of /bookFrame around it, and with pages and styles
// that no server cleaned. The reader as a whole is in example's BookReader.spec.js.
spec({ server: false, timeout: 60 })

browser.runInPage({
    styles: [],
    scripts: [],
    test: "/files/component/webroot/test/client/pages/WebrootBookPage.page.js",
})
