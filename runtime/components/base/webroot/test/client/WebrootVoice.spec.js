/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// Talking to who is near (js/WebrootVoice.js), on one bare page with a made-up socket and connection and the time by hand. What the
// server lets through is its own (moqui-host notws/room_tests.rs, moqui-rtc voices_tests.rs).
spec({server: false, timeout: 60})

browser.runInPage({
    scripts: ["/libs/vue/vue.runtime.global.prod.js", "/js/MoquiLib.js", "/js/WebrootCall.js", "/js/WebrootVoice.js"],
    test: "/files/component/webroot/test/client/pages/WebrootVoice.page.js"
})
