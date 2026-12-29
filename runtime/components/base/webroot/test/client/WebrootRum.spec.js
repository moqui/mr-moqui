/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
// Real-user monitoring (js/WebrootRum.js): its OTLP builders, sampling and masking, and, with RUM on, a request's
// traceparent and the span it posts; client events: the level gate (off starts nothing), attempts, input counts read
// with no value or key, frustration and abandoned forms; and the private pages, where nothing is recorded.
spec({ server: false, timeout: 60 })
browser.runInPage({
    scripts: ["/js/MoquiLib.js", "/js/WebrootRum.js"],
    test: "/files/component/webroot/test/client/pages/WebrootRum.page.js",
})
