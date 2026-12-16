// Assist looks at a shared screen: the sharer's page (js/WebrootCallLook.js, docs/ai/Assist.md A shared screen) with a fake track.
spec({ server: false, timeout: 30 })

browser.runInPage({
    scripts: ["/js/MoquiLib.js", "/js/MoquiL10n.js", "/js/WebrootFloats.js", "/js/WebrootCallKeys.js", "/js/WebrootCall.js"],
    test: "/files/component/webroot/test/client/pages/WebrootCallLook.page.js",
})
