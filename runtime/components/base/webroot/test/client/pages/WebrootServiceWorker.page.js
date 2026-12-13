/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
"use strict";
const origin = "https://moqui.example.test";
const get = (path, headers) => new Request(origin + path, { headers: headers || {} });
test("only a library file or a versioned static file, asked with no credential header, is cacheable", () => {
    assert.equal(cacheable(get("/libs/quasar/quasar.js"), origin), true);
    assert.equal(cacheable(get("/js/MoquiLib.js?v=abc"), origin), true);
    assert.equal(cacheable(get("/css/WebrootVue.qvt.css?v=1"), origin), true);
    // a versioned answer that is no static file, or under a signed-in path, is not
    assert.equal(cacheable(get("/rest/s1/moqui/users?v=1"), origin), false);
    assert.equal(cacheable(get("/apps/system/Export.js?v=1"), origin), false);
    assert.equal(cacheable(get("/qapps/x?v=1"), origin), false);
    assert.equal(cacheable(get("/report.csv?v=1"), origin), false);
    assert.equal(cacheable(get("/dav/files/a.png?v=1"), origin), false);
    assert.equal(cacheable(get("/js/MoquiLib.js"), origin), false);
    assert.equal(cacheable(get("/js/MoquiLib.js?v=1", { Authorization: "Bearer x" }), origin), false);
    assert.equal(cacheable(new Request("https://other.example.test/libs/a.js"), origin), false);
    assert.equal(cacheable(new Request(origin + "/libs/a.js", { method: "POST", body: "x" }), origin), false);
});
test("only a whole answer marked public is kept", () => {
    const answer = (control, status) => new Response("x", { status: status || 200, headers: control ? { "Cache-Control": control } : {} });
    // a Response made in the page is of type default, not basic: the rule on the headers is what this checks
    const kept = (response) => keepable(Object.defineProperty(response, "type", { value: "basic" }));
    assert.equal(kept(answer("max-age=86400, must-revalidate, public")), true);
    assert.equal(kept(answer("public, max-age=31536000, immutable")), true);
    assert.equal(kept(answer("")), false);
    assert.equal(kept(answer("max-age=60")), false);
    assert.equal(kept(answer("public, no-store")), false);
    assert.equal(kept(answer("no-cache, no-store, must-revalidate, private")), false);
    assert.equal(kept(answer("public", 206)), false);
    assert.equal(keepable(answer("public")), false);
});
test("a text's one-time code adds a Copy action that opens its message to copy it; no code, no action", () => {
    const shown = notificationOf({ kind: "message", senderName: "+15550100", snippet: "Your code is 482913", eventSeq: 7,
        link: "/qapps/BasicComms/Chat?chatRoomId=R1", otp: { code: "482913" } });
    assert.deepEqual(shown.options.actions, [{ action: "copy", title: "Copy 482913" }]);
    assert.equal(shown.options.data.copyLink, "/qapps/BasicComms/Chat?chatRoomId=R1&eventSeq=7&copyCode=1");
    assert.equal(notificationOf({ kind: "message", snippet: "Hi", link: "/qapps" }).options.actions, undefined);
    assert.equal(notificationOf({ kind: "message", otp: { code: "<b>" } }).options.actions, undefined, "a code is digits only");
});
test("a versioned file is kept only when its v names its content, and its new version drops the copies of the others", () => {
    const answer = (control) => Object.defineProperty(new Response("x", { status: 200, headers: { "Cache-Control": control } }), "type", { value: "basic" });
    assert.equal(keepableFor(get("/js/WebrootVue.qvt.js?v=0123456789abcdef"), answer("public, max-age=31536000, immutable")), true);
    assert.equal(keepableFor(get("/js/WebrootCode.js?v=0123456789abcdef"), answer("max-age=86400, must-revalidate, public")), false);
    assert.equal(keepableFor(get("/libs/quasar/quasar.js"), answer("max-age=86400, must-revalidate, public")), true);
    const keys = ["/js/WebrootVue.qvt.js?v=aaaa", "/js/WebrootVue.qvt.js?v=bbbb", "/js/MoquiLib.js?v=aaaa", "/libs/a.js"].map((path) => origin + path);
    assert.deepEqual(otherVersions(keys, origin + "/js/WebrootVue.qvt.js?v=bbbb"), [origin + "/js/WebrootVue.qvt.js?v=aaaa"]);
    assert.deepEqual(otherVersions(keys, origin + "/js/Other.js?v=cccc"), []);
});
