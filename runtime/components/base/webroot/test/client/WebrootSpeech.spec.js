/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// moqui.speech (js/WebrootSpeech.js, plans/archive/Machine-Learning.md §2.10), in the page with a stand-in host
// (window.moquiDesktop.speech) and a stand-in fetch: the order of choice (the device's model, the server's gateway, the
// browser's API only where the server allows it), a server refusal passed by, the recording sent to the device as 16 kHz
// samples and to the server as a WAV, and a long text read a piece at a time, each made on the device.
spec({ server: false, timeout: 60 })

browser.runInPage({
    scripts: ["/js/MoquiLib.js", "/js/WebrootSpeech.js"],
    test: "/files/component/webroot/test/client/pages/WebrootSpeech.page.js",
})
