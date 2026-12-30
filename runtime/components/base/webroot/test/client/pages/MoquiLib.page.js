/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// MoquiLib in the page. moqui is /js/MoquiLib.js. assert and test come from the in-page harness.
// location stays the offline origin: a browser will not replace it, and oauthPopup reads that origin.
// loadScript uses the real document. A missing URL is the failed load; harness.allowProblems covers that 404.
"use strict";

test("type checks", () => {
    assert.ok(moqui.isString("a") && !moqui.isString(1));
    assert.ok(moqui.isArray([]) && !moqui.isArray({}));
    assert.ok(moqui.isPlainObject({}) && !moqui.isPlainObject([]) && !moqui.isPlainObject(null) && !moqui.isPlainObject(new Date()));
    assert.ok(moqui.isNumber(1) && moqui.isBoolean(false) && moqui.isFunction(() => 1));
    assert.ok(moqui.isEmptyObject({}) && moqui.isEmptyObject(null) && !moqui.isEmptyObject({ a: 1 }));
});

test("a tab keeps its id through a reload, a copy of the open tab gets its own, and it works without storage", () => {
    let now = 1000000;
    // a page of a tab: its own listeners over the tab's storage
    const pageOf = (kept) => {
        const on = {};
        return { on, kept, crypto, addEventListener: (type, fn) => (on[type] = fn), sessionStorage: { getItem: (key) => kept[key] || null,
            setItem: (key, value) => (kept[key] = value), removeItem: (key) => delete kept[key] } };
    };
    const tab = (page) => moqui.tabOf(page, () => now);
    assert.match(moqui.tab.id, /^[0-9a-f]{12}$/);
    assert.equal(moqui.tab.label, moqui.tab.id.slice(0, 4));
    const first = pageOf({}), id = tab(first).id;
    assert.deepEqual(first.kept, {}, "nothing is stored while the page is there");
    assert.notEqual(tab(pageOf(Object.assign({}, first.kept))).id, id, "a copy of the open tab");
    first.on.pagehide();
    now += 9000;
    const again = pageOf(first.kept);
    assert.equal(tab(again).id, id, "loaded again");
    assert.deepEqual(again.kept, {});
    again.on.pagehide();
    again.on.pageshow({ persisted: true });
    assert.deepEqual(again.kept, {}, "brought back as it was left");
    again.on.pagehide();
    now += 11000;
    assert.notEqual(tab(pageOf(again.kept)).id, id, "later than ten seconds");
    assert.match(tab(pageOf({ "moqui.tab": "<b>nonsense " + now })).id, /^[0-9a-f]{12}$/);
    const bare = pageOf({});
    Object.defineProperty(bare, "sessionStorage", { get() { throw new Error("denied"); } });
    assert.match(tab(bare).id, /^[0-9a-f]{12}$/);
    bare.on.pagehide();
});

test("one sound at a time in every tab: a voice message gives the music back, a video does not, and a call wins", () => {
    // the tabs of an account, each with its end of the channel
    const channels = [];
    const tab = () => {
        const page = { crypto, on: {}, addEventListener: (type, fn) => (page.on[type] = fn) };
        const channel = { postMessage: (data) => channels.forEach((other) => { if (other !== channel) other.onmessage({ data }); }) };
        channels.push(channel);
        return { page, sound: moqui.soundOf(channel, page) };
    };
    const told = [];
    const play = (where, name, kind) => where.sound.claim({ kind, pause: (by) => told.push(name + " paused by " + by), resume: () => told.push(name + " again") });
    const heard = (action) => { told.length = 0; const out = action(); return [told.join(), out]; };
    const [one, two] = [tab(), tab()];

    const [, music] = heard(() => play(one, "music", "music"));
    const [first, voice] = heard(() => play(two, "voice", "voice"));
    assert.equal(first, "music paused by voice");
    // the next message at once: the music waits for the last
    const [next, second] = heard(() => play(one, "second", "voice"));
    assert.equal(next, "voice paused by voice");
    assert.equal(heard(() => voice.release())[0], "");
    assert.equal(heard(() => second.release())[0], "music again");
    assert.ok(music.isHeld);
    // the person stopped the message: nothing begins by itself
    const [, stopped] = heard(() => play(two, "voice", "voice"));
    assert.equal(heard(() => stopped.release(false))[0], "");

    heard(() => play(one, "music", "music"));
    const [paused, film] = heard(() => play(two, "film", "video"));
    assert.equal(paused, "music paused by video");
    assert.equal(heard(() => film.release())[0], "");

    heard(() => play(one, "music", "music"));
    const [byCall, call] = heard(() => play(one, "call", "call"));
    assert.equal(byCall, "music paused by call");
    for (const where of [one, two]) {
        const [refused, during] = heard(() => play(where, "voice", "voice"));
        assert.deepEqual([refused, during.isHeld], ["voice paused by call", false]);
    }
    assert.ok(call.isHeld);
    assert.equal(heard(() => call.release())[0], "");
    // one call rings in both tabs, and nobody answers: the music waits for both rings
    heard(() => play(one, "music", "music"));
    const rings = [one, two].map((where) => play(where, "ring", "ring"));
    assert.deepEqual(rings.map((ring) => heard(() => ring.release())[0]), ["", "music again"]);
    // the page of a message goes
    heard(() => play(one, "music", "music"));
    heard(() => play(two, "voice", "voice"));
    assert.equal(heard(() => two.page.on.pagehide())[0], "music again");
});

test("a file that is being made is waited for, and one that is not there says why", async () => {
    const ask = window.fetch, asked = [];
    let answers = [];
    window.fetch = async (url, options) => { asked.push(options.headers.Range); return answers.shift()(); };
    const busy = () => new Response("", { status: 503, headers: { "Retry-After": "0" } });
    const why = async (given, more = {}) => {
        answers = given;
        let preparing = 0;
        const { reason, text } = await moqui.whyNoMedia({ src: location.origin + "/film", error: null, readyState: 1, ...more }, { onPreparing: () => preparing++ });
        return [reason, text, preparing].join("|");
    };
    try {
        assert.equal(await why([busy, busy, () => new Response("a", { status: 206 })]), "ready||2");
        // the copy of a song is there after a moment: the first wait is short, whatever the server says
        const from = Date.now(), later = () => new Response("", { status: 503, headers: { "Retry-After": "20" } });
        assert.equal(await why([later, () => new Response("a", { status: 206 })]), "ready||1");
        assert.ok(Date.now() - from < 5000);
        assert.equal(await why([() => new Response("a", { status: 206 })]), "unreadable||0");
        assert.equal(await why([() => new Response("a", { status: 206 })], { error: { code: 2 } }), "ready||0");
        // one that never had its metadata may have been asked for just before it was ready
        const bare = () => why([() => new Response("a", { status: 206 })], { readyState: 0 });
        assert.deepEqual([await bare(), await bare()], ["ready||0", "unreadable||0"]);
        assert.equal(await why([() => Response.json({ errorCode: 404, errors: "No copy" }, { status: 404 })]), "missing|No copy|0");
        assert.equal(await why([() => { throw new TypeError("offline"); }]), "network||0");
        assert.ok(asked.every((range) => range === "bytes=0-0"));
    } finally { window.fetch = ask; }
});

test("an element with data-sound claims its sound as it is played and as it ends", () => {
    const el = Object.assign(document.createElement("audio"), { loop: false });
    let isPaused = true;
    Object.defineProperty(el, "paused", { get: () => isPaused });
    el.pause = () => { isPaused = true; };
    el.dataset.sound = "voice";
    document.body.append(el);
    const music = [];
    moqui.sound.claim({ kind: "music", pause: (by) => music.push(by), resume: () => music.push("again") });
    try {
        isPaused = false;
        el.dispatchEvent(new Event("play"));
        isPaused = true;
        el.dispatchEvent(new Event("pause"));
        el.dispatchEvent(new Event("ended"));
        assert.deepEqual(music, ["voice", "again"]);
        isPaused = false;
        el.dispatchEvent(new Event("play"));
        moqui.sound.claim({ kind: "video" });
        assert.ok(isPaused);
    } finally {
        el.remove();
    }
});

test("deepCopy copies objects and lists and leaves values", () => {
    const source = { a: [1, { b: 2 }], c: "x", d: null };
    const copy = moqui.deepCopy(source);
    assert.deepEqual(copy, source);
    copy.a[1].b = 3;
    assert.equal(source.a[1].b, 2);
    assert.equal(moqui.deepCopy(5), 5);
    assert.equal(moqui.deepCopy(null), null);
});

test("lists are equal in order, or ignoring order, and empty is equal to missing", () => {
    assert.ok(moqui.arraysEqual([1, 2], [1, 2]));
    assert.ok(!moqui.arraysEqual([1, 2], [2, 1]));
    assert.ok(moqui.arraysEqual([1, 2], [2, 1], true));
    assert.ok(!moqui.arraysEqual([1, 2], [1], true));
    assert.ok(moqui.arraysEqual(null, []));
    assert.ok(moqui.arraysEqual([], undefined));
    assert.ok(!moqui.arraysEqual(["a"], null));
    assert.ok(moqui.arraysEqual("a", "a"));
});

test("a mask placeholder equals an empty value", () => {
    assert.ok(moqui.equalsOrPlaceholder("", null));
    assert.ok(moqui.equalsOrPlaceholder(undefined, ""));
    assert.ok(moqui.equalsOrPlaceholder("", "__-__"));
    assert.ok(moqui.equalsOrPlaceholder("__-__", ""));
    assert.ok(!moqui.equalsOrPlaceholder("a", "b"));
    assert.ok(moqui.equalsOrPlaceholder("a", "a"));
});

test("isOneTime tells the values made anew at each draw by the name of their field", () => {
    assert.deepEqual(["operationKey", "serviceOperationKey", "operationId", "operationId_2", "createFormKey", "bulkKey", "moveOperationId", "operationIds", "orderId", "lastUpdatedStamp"].filter(moqui.isOneTime),
        ["operationKey", "serviceOperationKey", "operationId", "operationId_2", "createFormKey", "bulkKey"]);
});

test("fieldValuesDiff finds a changed value or list", () => {
    assert.ok(!moqui.fieldValuesDiff({ a: "1", b: ["x", "y"], c: "" }, { a: "1", b: ["y", "x"], c: null }));
    assert.ok(moqui.fieldValuesDiff({ a: "1", b: ["x"] }, { a: "1", b: ["x", "y"] }));
    assert.ok(moqui.fieldValuesDiff({ a: "2" }, { a: "1" }));
    assert.ok(moqui.fieldChanged({ a: "2" }, { a: "1" }, "a"));
    assert.ok(!moqui.fieldChanged({ a: "1" }, { a: "1" }, "a"));
});

test("a fetch that follows no redirect asks once more after one, and then refuses", async () => {
    const prior = window.fetch, asked = [];
    const redirected = { type: "opaqueredirect", status: 0 }, answered = new Response("{}");
    let answers;
    window.fetch = async (url, options) => {
        asked.push([url, options.method, options.redirect]);
        const answer = answers.shift();
        if (answer === redirected && options.redirect === "error") throw new TypeError("redirect");
        return answer;
    };
    try {
        answers = [answered];
        assert.equal(await moqui.fetchHere("/a", { method: "POST" }), answered);
        assert.deepEqual(asked, [["/a", "POST", "manual"]]);
        answers = [redirected, answered];
        assert.equal(await moqui.fetchHere("/b", { method: "POST" }), answered);
        assert.deepEqual(asked.slice(1), [["/b", "POST", "manual"], ["/b", "POST", "error"]]);
        answers = [redirected, redirected];
        assert.equal(await moqui.fetchHere("/c").catch(error => error.name), "TypeError");
        assert.equal(asked.length, 5);
    } finally { window.fetch = prior; }
});

test("that fetch says what the page was opened for, to this site alone, beside the caller's own headers", async () => {
    const [prior, kept] = [window.fetch, moqui.pageParameters], asked = [];
    window.fetch = async (url, options) => {
        const headers = new Headers(options.headers);
        asked.push([headers.get(moqui.PAGE_PARAMETERS), headers.get("Accept"), options.method]);
        return options.redirect === "manual" ? { type: "opaqueredirect", status: 0 } : new Response("{}");
    };
    try {
        moqui.pageParameters = { placeId: "P 1" };
        await moqui.fetchHere("/apps/home/save", { method: "POST" });
        await moqui.fetchHere(window.location.origin + "/apps/home/data", { headers: { Accept: "text/html" } });
        await moqui.fetchHere("/apps/home/data", { headers: new Headers({ Accept: "text/html", [moqui.PAGE_PARAMETERS]: "placeId=P2" }) });
        await moqui.fetchHere("https://elsewhere.test/data", { headers: { Accept: "text/html" } });
        const twice = (one) => [one, one];
        assert.deepEqual(asked, [...twice(["placeId=P%201", null, "POST"]), ...twice(["placeId=P%201", "text/html", undefined]),
            ...twice(["placeId=P2", "text/html", undefined]), ...twice([null, "text/html", undefined])]);
    } finally { [window.fetch, moqui.pageParameters] = [prior, kept]; }
});

test("search text round trips with encoding and repeated names", () => {
    const text = moqui.objToSearch({ a: "x y&z", b: ["1", "2"], c: null, d: 0 });
    assert.equal(text, "a=x%20y%26z&b=1&b=2&d=0");
    assert.deepEqual(moqui.searchToObj(text), { a: "x y&z", b: ["1", "2"], d: "0" });
    assert.deepEqual(moqui.searchToObj(""), {});
    assert.deepEqual(moqui.searchToObj("a=b+c&=skip&novalue"), { a: "b c" });
    assert.equal(moqui.objToSearch(null), "");
});

test("a href splits and joins", () => {
    const info = moqui.parseHref("https://example.com:8443/qapps/tools/Foo?a=1&b=x%20y#top");
    assert.equal(info.protocol, "https");
    assert.equal(info.host, "example.com:8443");
    assert.equal(info.path, "/qapps/tools/Foo");
    assert.equal(info.name, "Foo");
    assert.equal(info.hash, "top");
    assert.deepEqual(info.query, { a: "1", b: "x y" });
    assert.equal(moqui.makeHref(info), "https://example.com:8443/qapps/tools/Foo?a=1&b=x%20y#top");
    assert.equal(moqui.makeHref({ path: "/p", query: { q: "1 2" } }), "/p?q=1%202");
    assert.equal(moqui.parseHref("/a/b").path, "/a/b");
    assert.equal(moqui.parseHref("http://host").host, "host");
    assert.equal(moqui.parseHref("/a?x=1?2").search, "x=1?2");
});

test("html encoding", () => {
    assert.equal(moqui.htmlEncode(`<a href="x">T&C's</a>`), "&lt;a href=&quot;x&quot;&gt;T&amp;C&#39;s&lt;/a&gt;");
    assert.equal(moqui.htmlEncode(null), "");
    assert.equal(moqui.htmlDecode("&lt;b&gt; &amp;amp; &quot;q&quot;"), '<b> &amp; "q"');
});

test("number text checks and parsing", () => {
    assert.ok(moqui.isStringNumber("1,234.50") && moqui.isStringNumber("-5") && !moqui.isStringNumber("1a") && !moqui.isStringNumber(5));
    assert.ok(moqui.isStringInteger("1,234") && !moqui.isStringInteger("1.5"));
    assert.equal(moqui.parseNumber("1,234.5"), 1234.5);
    assert.equal(moqui.parseNumber("1,234"), 1234);
    moqui.setNumberSeparators("de-DE");
    assert.equal(moqui.parseNumber("1.234,5"), 1234.5);
    // a number as a program writes it, where it is not one that a dot groups, as the server reads it
    assert.deepEqual(["65000.5", "12.5", "0.125", "1.234"].map(moqui.parseNumber), [65000.5, 12.5, 0.125, 1234]);
    moqui.setNumberSeparators("en-US");
    assert.equal(moqui.parseNumber("1,234.5"), 1234.5);
});

test("the separators are the server's where its table is loaded, and those of a grouped number where it is not", () => {
    const l10n = moqui.l10n;
    try {
        delete moqui.l10n;
        // Spanish does not group 1000.5, which gave no grouping separator
        moqui.setNumberSeparators("es");
        assert.deepEqual([moqui.thousandSeparator, moqui.decimalSeparator], [".", ","]);
        moqui.l10n = { separators: (locale) => (locale === "de_AT" ? [".", ","] : [",", "."]) };
        moqui.setNumberSeparators("de_AT");
        assert.equal(moqui.parseNumber("65.000"), 65000);
    } finally {
        if (l10n) moqui.l10n = l10n; else delete moqui.l10n;
        moqui.setNumberSeparators("en-US");
    }
});

test("a number input's decimal of three places is sent with a zero after it where numbers have a decimal comma", () => {
    const form = document.createElement("form");
    form.innerHTML = '<input type="number" step="any" name="weight" value="1.234"><input type="number" step="any" name="amount" value="65000.5">' +
        '<input type="number" name="count" value="65000"><input name="text" value="1.234">';
    const sent = () => { const data = new FormData(form); moqui.sendNumbers(form, data); return Object.fromEntries(data.entries()); };
    moqui.setNumberSeparators("de-DE");
    assert.deepEqual(sent(), { weight: "1.2340", amount: "65000.5", count: "65000", text: "1.234" });
    // a number of a script or of a screen's data in a request's parameters; a text is a code or a name, sent as it is
    assert.equal(moqui.objToSearch({ weight: 1.234, codes: ["1.234", 7.125], count: 65000, half: 0.5 }), "weight=1.2340&codes=1.234&codes=7.1250&count=65000&half=0.5");
    moqui.setNumberSeparators("en-US");
    assert.equal(sent().weight, "1.234");
    assert.equal(moqui.objToSearch({ weight: 1.234 }), "weight=1.234");
});

test("the $mq global is the library, for the field rules the server writes", () => {
    assert.equal(globalThis.$mq, moqui);
});

test("LruMap keeps the most recently used entries", () => {
    const map = new moqui.LruMap(2);
    map.put("a", 1);
    map.put("b", 2);
    assert.equal(map.get("a"), 1);
    map.put("c", 3);
    assert.ok(map.containsKey("a") && map.containsKey("c") && !map.containsKey("b"));
    map.remove("a");
    assert.ok(!map.containsKey("a"));
    assert.deepEqual(map.lruList, ["c"]);
});

test("debounce runs once after the wait", async () => {
    let calls = 0;
    const fn = moqui.debounce((value) => { calls += value; }, 20);
    fn(1); fn(1); fn(1);
    assert.equal(calls, 0);
    await new Promise((resolve) => setTimeout(resolve, 60));
    assert.equal(calls, 1);
});

test("a component file splits into template, script and style", () => {
    const styles = [];
    const comp = moqui.parseVue(`<template><div class="a">{{x}}</div></template>
        <script>
        module.exports = { data: function () { return { x: 3 }; }, name: "Demo" };
        </script>
        <style scoped>.a { color: red }</style>`, (text, scoped) => styles.push([text, scoped]));
    assert.equal(comp.template, '<div class="a">{{x}}</div>');
    assert.equal(comp.name, "Demo");
    assert.equal(comp.data().x, 3);
    assert.deepEqual(styles, [[".a { color: red }", true]]);

    const exported = moqui.parseVue("<template><p/></template><script>export default { props: ['id'] }</script>");
    assert.deepEqual(exported.props, ["id"]);
    const defined = moqui.parseVue("<script>define([], function () { return { methods: { go() {} } }; });</script>");
    assert.equal(typeof defined.methods.go, "function");
    assert.deepEqual(moqui.parseVue("no parts here"), {});
});

test("request sends the token on writes, parses json, and rejects with the response on an error", async () => {
    const calls = [];
    globalThis.fetch = (url, init) => {
        calls.push([url, init]);
        const ok = !String(url).includes("fail");
        return Promise.resolve({
            ok, status: ok ? 200 : 500, statusText: "",
            headers: new Map([["X-CSRF-Token", "t2"], ["X-Moqui-Preferences", encodeURIComponent(JSON.stringify({ SHELL_DENSITY: "compact", KEYMAP: "É" }))]]),
            text: () => Promise.resolve(ok ? '{"a":1}' : '{"errors":"bad"}')
        });
    };
    moqui.sessionToken = "t1";
    let seen = "";
    moqui.onSessionToken = (token) => { seen = token; };
    // the preferences the request set, decoded for the page to apply
    const preferences = [];
    moqui.onPreferences = (map) => preferences.push(map);
    // a Map stands in for Headers: get() works on both
    const good = await moqui.request("/x", { method: "post", params: { a: "b c" } });
    assert.deepEqual(good.json, { a: 1 });
    assert.equal(calls[0][1].headers["X-CSRF-Token"], "t1");
    assert.equal(calls[0][1].body, "a=b%20c");
    assert.equal(seen, "t2");
    assert.deepEqual(preferences[0], { SHELL_DENSITY: "compact", KEYMAP: "É" });
    delete moqui.onPreferences;
    await moqui.request("/x?y=1", { params: { a: 1 } });
    assert.equal(calls[1][0], "/x?y=1&a=1");
    assert.equal(calls[1][1].headers["X-CSRF-Token"], undefined);
    await assert.rejects(moqui.request("/fail"), (err) => err.status === 500 && err.json.errors === "bad");
    delete globalThis.fetch;
});

// v5.0.0-4.2.5: an address longer than the server takes is not sent, and answers its caller as the server's 414 would
test("request does not send an address longer than the server takes", async () => {
    const sent = [], config = moqui.config;
    globalThis.fetch = (url) => {
        sent.push(url);
        return Promise.resolve({ ok: true, status: 200, statusText: "", headers: new Map(), text: () => Promise.resolve("{}") });
    };
    try {
        moqui.config = { maxUriLength: 200 };
        await moqui.request("/x", { params: { a: "b".repeat(190) } });
        await moqui.request("/x", { method: "post", params: { a: "b".repeat(5000) } });
        assert.equal(sent.length, 2);
        await assert.rejects(moqui.request("/x", { params: { a: "b".repeat(200) } }), (err) => err.status === 414 && !err.ok);
        // counted as it is sent, percent-encoded, and without the origin
        await assert.rejects(moqui.request("/x?a=" + "é".repeat(40)), (err) => err.status === 414);
        await moqui.request(window.location.origin + "/x?a=" + "b".repeat(190));
        assert.equal(sent.length, 3);
        moqui.config = undefined;
        assert.equal(moqui.maxUriLength(), 8192);
    } finally { moqui.config = config; delete globalThis.fetch; }
});

// docs/ui/Qvt-Client.md, "Page parameters"
test("what the page was opened for goes with its requests to this site and in the links of the apps that declare it", async () => {
    const kept = [moqui.pageParameters, moqui.pageParameterNames];
    const sent = [];
    globalThis.fetch = (url, init) => {
        sent.push(init.headers[moqui.PAGE_PARAMETERS]);
        return Promise.resolve({ ok: true, status: 200, statusText: "", headers: new Map(), text: () => Promise.resolve("{}") });
    };
    try {
        moqui.pageParameters = { placeId: "P 1" };
        moqui.pageParameterNames = {};
        const told = new Map([[moqui.PAGE_PARAMETERS, "placeId=P%201&roomId="]]);
        assert.deepEqual(moqui.toldPageParameters("/qapps/home/Find", told), { placeId: "P 1", roomId: "" });
        assert.equal(moqui.toldPageParameters("/qapps/plain", new Map()), null);
        await moqui.request("/apps/plain/data");
        await moqui.request(window.location.origin + "/apps/home/data");
        await moqui.request("https://elsewhere.test/data");
        // a request that is not of the page as it is now says its own, or none
        await moqui.request("/apps/home/send", { pageParameters: {} });
        assert.deepEqual(sent, ["placeId=P%201", "placeId=P%201", undefined, undefined]);
        assert.deepEqual(moqui.tabHeaders(), { [moqui.PAGE_PARAMETERS]: "placeId=P%201" });
        moqui.pageSuite = "home";
        assert.deepEqual(moqui.tabHeaders(), { [moqui.PAGE_PARAMETERS]: "placeId=P%201", [moqui.PAGE_SUITE]: "home" });
        moqui.pageSuite = "";
        const linked = [["/apps/home/Find", "/apps/home/Find?placeId=P%201"], ["/qapps/home?a=1&placeId=#top", "/qapps/home?a=1&placeId=P%201#top"],
            ["/apps/home/Find?placeId=P2", "/apps/home/Find?placeId=P2"], ["/apps/plain?a=1", "/apps/plain?a=1"], ["/apps/homestead", "/apps/homestead"]];
        linked.forEach(([url, expected]) => assert.equal(moqui.withPageParameters(url), expected));
        assert.deepEqual(["?placeId=P2", "?placeId=P%201", "?placeId=", ""].map((query) => moqui.ofOtherPage("/qapps/home/Find" + query)), [true, false, false, false]);
        assert.equal(moqui.ofOtherPage("/qapps/plain?placeId=P2"), false);
    } finally { [moqui.pageParameters, moqui.pageParameterNames] = kept; delete globalThis.fetch; }
});

test("a qjs response is an object expression, define, or statements", () => {
    assert.equal(moqui.evalComponentJs("{ data: function () { return { a: 1 }; } }").data().a, 1);
    assert.equal(moqui.evalComponentJs("define([], function () { return { name: 'D' }; });").name, "D");
    assert.equal(moqui.evalComponentJs("var x = { name: 'S' }; return x;").name, "S");
    assert.throws(() => moqui.evalComponentJs("{ nope"));
});

test("loadScript: a failed load rejects every waiter and a later call tries again; a load is shared", async () => {
    // document cannot be replaced. A missing URL is the failed load, and a real file is the one that loads.
    harness.allowProblems();
    const savedError = console.error;
    console.error = () => {};
    const realCreate = document.createElement.bind(document);
    let created = 0;
    document.createElement = function (tag) {
        const node = realCreate(tag);
        if (String(tag).toLowerCase() === "script") created += 1;
        return node;
    };
    const missing = "/js/__moqui_load_script_missing__.js";
    const present = "/files/component/webroot/test/client/pages/load-ok.js";
    try {
        moqui.scriptLoads.clear();
        const calls = [];
        const first = moqui.loadScript(missing, (error) => calls.push(error ? "error" : "ok"));
        const second = moqui.loadScript(missing);
        await assert.rejects(first, /Error loading script \/js\/__moqui_load_script_missing__\.js/);
        await assert.rejects(second, /Error loading script/);
        assert.deepEqual(calls, ["error"]);
        assert.equal(created, 1, "the waiters share one load");
        assert.equal(document.head.querySelectorAll('script[src*="__moqui_load_script_missing__"]').length, 0, "the failed element is removed");
        const script = await moqui.loadScript(present);
        assert.equal(script.dataset.mqState, "loaded");
        assert.equal(await moqui.loadScript(present), script);
        assert.equal(created, 2);
        const savedRetry = moqui.retryValidateCallback;
        moqui.retryValidateCallback = (callback, validate, count, onFail) => (validate() ? callback() : onFail());
        try {
            await assert.rejects(moqui.loadScript(present, null, () => false), /library is not there/);
            assert.equal(await moqui.loadScript(present, null, () => true), script);
        } finally {
            moqui.retryValidateCallback = savedRetry;
        }
    } finally {
        moqui.scriptLoads.clear();
        document.createElement = realCreate;
        console.error = savedError;
    }
});

// MR Upgrade round 2 (plans/archive/MR-Upgrade-Framework.md, Round 2 browser check): a browser kept a day-old WebrootVue.qvt.js after
// an upgrade, as the footer's scripts had no ?v=. A script or style sheet of this server loaded later gets the page's version,
// the client's (WebrootVue.qvt.js's content version).
test("a script or style sheet of this server loaded later gets the page's ?v=, and one with a query or of another site does not", async () => {
    const saved = moqui.assetVersion;
    const client = document.createElement("script");
    client.type = "text/x-not-run";
    client.src = "/js/WebrootVue.qvt.js?v=0123456789abcdef";
    try {
        document.head.appendChild(client);
        assert.equal(moqui.pageAssetVersion(), "0123456789abcdef");
        moqui.assetVersion = null;
        assert.equal(moqui.versionedAsset("/js/WebrootMap.js"), "/js/WebrootMap.js?v=0123456789abcdef");
        client.remove();
        moqui.assetVersion = "";
        assert.equal(moqui.versionedAsset("/js/WebrootCode.js"), "/js/WebrootCode.js");
        moqui.assetVersion = "18f3a";
        assert.equal(moqui.versionedAsset("/js/WebrootCode.js"), "/js/WebrootCode.js?v=18f3a");
        assert.equal(moqui.versionedAsset("/css/x.css"), "/css/x.css?v=18f3a");
        assert.equal(moqui.versionedAsset("/libs/marked/marked.umd.min.js"), "/libs/marked/marked.umd.min.js?v=18f3a");
        for (const kept of ["/js/a.js?x=1", "//cdn.example/a.js", "https://cdn.example/a.js", "/clientLibrary/chart", "/js/a.json", null]) {
            assert.equal(moqui.versionedAsset(kept), kept, String(kept));
        }
        moqui.scriptLoads.clear();
        const script = await moqui.loadScript("/files/component/webroot/test/client/pages/load-ok.js");
        assert.equal(script.getAttribute("src"), "/files/component/webroot/test/client/pages/load-ok.js?v=18f3a");
    } finally {
        client.remove();
        moqui.assetVersion = saved;
        moqui.scriptLoads.clear();
    }
});

// A browser window for oauthPopup: open() gives a popup whose location and closed state a test drives, window
// messages go to the listeners added, and a BroadcastChannel stand-in delivers what a test posts on it.
function oauthWindow({ blocked } = {}) {
    const saved = {};
    const names = ["open", "addEventListener", "removeEventListener", "BroadcastChannel"];
    names.forEach((name) => { saved[name] = Object.getOwnPropertyDescriptor(globalThis, name); });
    const listeners = new Set();
    const channels = new Set();
    const popup = { closed: false, location: { href: "" }, close() { this.closed = true; } };
    const win = {
        popup, listeners, channels, origin: location.origin,
        message: (data, origin, source) => listeners.forEach((listener) => listener({ data, origin, source })),
        broadcast: (data) => channels.forEach((channel) => channel.onmessage && channel.onmessage({ data })),
        restore: () => names.forEach((name) => {
            if (saved[name]) Object.defineProperty(globalThis, name, saved[name]);
            else delete globalThis[name];
        }),
    };
    globalThis.open = () => (blocked ? null : popup);
    globalThis.addEventListener = (type, listener) => { if (type === "message") listeners.add(listener); };
    globalThis.removeEventListener = (type, listener) => { listeners.delete(listener); };
    globalThis.BroadcastChannel = class {
        constructor(name) { this.name = name; channels.add(this); }
        postMessage() {}
        close() { channels.delete(this); }
    };
    return win;
}

const waitFor = async (check) => {
    for (let i = 0; i < 200 && !check(); i++) await new Promise((resolve) => setTimeout(resolve, 5));
};

test("oauthPopup takes the outcome only from its own origin and window, with no extra fields", async () => {
    const win = oauthWindow();
    try {
        const started = moqui.oauthPopup(async () => ({ authUrl: "https://accounts.example.com/auth?x=1", signInId: "S1" }),
            async () => ({ status: "pending" }), { pollMs: 5 });
        await waitFor(() => win.popup.location.href);
        assert.equal(win.popup.location.href, "https://accounts.example.com/auth?x=1");
        const outcome = { type: "moqui-email-oauth", signInId: "S1", status: "success", emailAccountId: "A1",
            emailAddress: "ann@example.com", accessToken: "never" };
        win.message(outcome, "https://evil.example.com", win.popup);
        win.message(outcome, win.origin, {});
        win.message({ ...outcome, signInId: "OTHER" }, win.origin, win.popup);
        win.message(outcome, win.origin, win.popup);
        const result = await started;
        assert.equal(result.status, "success");
        assert.equal(result.emailAccountId, "A1");
        assert.equal(result.accessToken, undefined);
        assert.equal(win.listeners.size, 0);
        assert.equal(win.channels.size, 0);
    } finally {
        win.restore();
    }
});

test("oauthPopup hears a window cut off from the page on the channel, and asks the status once it is closed", async () => {
    let win = oauthWindow();
    try {
        const started = moqui.oauthPopup(async () => ({ authUrl: "https://login.example.com/a", signInId: "S2" }),
            async () => ({ status: "pending" }), { pollMs: 5 });
        await waitFor(() => win.popup.location.href);
        win.broadcast({ type: "moqui-email-oauth", signInId: "S2", status: "error", errorCode: "addressMismatch", expectedAddress: "a@x.com" });
        const result = await started;
        assert.equal(result.errorCode, "addressMismatch");
        assert.equal(result.expectedAddress, "a@x.com");
    } finally {
        win.restore();
    }
    // the window closed with no message: the status says how it ended, or after a short wait that it was closed
    win = oauthWindow();
    try {
        let asked = 0;
        const started = moqui.oauthPopup(async () => ({ authUrl: "https://login.example.com/a", signInId: "S3" }),
            async (id) => { asked++; assert.equal(id, "S3"); return { status: "success", emailAccountId: "A3" }; },
            { pollMs: 5, cutOffMs: 0 });
        await waitFor(() => win.popup.location.href);
        win.popup.closed = true;
        const result = await started;
        assert.equal(result.status, "success");
        assert.equal(result.emailAccountId, "A3");
        assert.ok(asked >= 1);
    } finally {
        win.restore();
    }
    win = oauthWindow();
    try {
        const started = moqui.oauthPopup(async () => ({ authUrl: "https://login.example.com/a", signInId: "S4" }),
            async () => ({ status: "pending" }), { pollMs: 5, cutOffMs: 0, closedWaitMs: 20 });
        await waitFor(() => win.popup.location.href);
        win.popup.closed = true;
        const result = await started;
        assert.equal(result.status, "cancelled");
        assert.equal(result.errorCode, "closed");
    } finally {
        win.restore();
    }
});

test("oauthPopup asks the status while a window cut off from the page is open, gives up after cutOffWaitMs, and cancels", async () => {
    // Google's page cuts the window off (it reads as closed at once): the first status that is not pending ends the wait
    let win = oauthWindow();
    try {
        let asked = 0;
        const started = moqui.oauthPopup(async () => ({ authUrl: "https://accounts.example.com/a", signInId: "S5" }),
            async () => (++asked < 3 ? { status: "pending" } : { status: "success", emailAccountId: "A5" }), { pollMs: 5, statusPollMs: 5 });
        await waitFor(() => win.popup.location.href);
        win.popup.closed = true;
        const result = await started;
        assert.equal(result.status, "success");
        assert.equal(result.emailAccountId, "A5");
        assert.equal(asked, 3);
    } finally {
        win.restore();
    }
    // the status is asked while the window is open too, so a lost message does not leave it waiting
    win = oauthWindow();
    try {
        const started = moqui.oauthPopup(async () => ({ authUrl: "https://accounts.example.com/a", signInId: "S6" }),
            async () => ({ status: "error", errorCode: "expired", message: "The sign-in took too long." }), { pollMs: 5, statusPollMs: 5 });
        const result = await started;
        assert.equal(result.errorCode, "expired");
        assert.equal(win.popup.closed, false);
    } finally {
        win.restore();
    }
    // cut off and never answered: timedOut after cutOffWaitMs, the window closed
    win = oauthWindow();
    try {
        const started = moqui.oauthPopup(async () => ({ authUrl: "https://accounts.example.com/a", signInId: "S7" }),
            async () => ({ status: "pending" }), { pollMs: 5, statusPollMs: 5, cutOffWaitMs: 40 });
        await waitFor(() => win.popup.location.href);
        win.popup.closed = true;
        const result = await started;
        assert.equal(result.status, "cancelled");
        assert.equal(result.errorCode, "timedOut");
        assert.equal(win.listeners.size, 0);
    } finally {
        win.restore();
    }
    // the handle's cancel(): cancelled, the window closed, nothing left listening
    win = oauthWindow();
    try {
        const started = moqui.oauthPopup(async () => ({ authUrl: "https://accounts.example.com/a", signInId: "S8" }),
            async () => ({ status: "pending" }), { pollMs: 5 });
        assert.equal(typeof started.cancel, "function");
        await waitFor(() => win.popup.location.href);
        started.cancel();
        const result = await started;
        assert.equal(result.status, "cancelled");
        assert.equal(result.errorCode, "cancelled");
        assert.equal(result.signInId, "S8");
        assert.ok(win.popup.closed);
        assert.equal(win.listeners.size, 0);
        assert.equal(win.channels.size, 0);
    } finally {
        win.restore();
    }
});

test("oauthPopup reports a blocked window, a start that failed, and a URL that is not http", async () => {
    let win = oauthWindow({ blocked: true });
    try {
        const result = await moqui.oauthPopup(async () => ({ authUrl: "https://x.example.com", signInId: "S" }), async () => ({}));
        assert.equal(result.errorCode, "popupBlocked");
    } finally {
        win.restore();
    }
    win = oauthWindow();
    try {
        const result = await moqui.oauthPopup(async () => { throw new Error("Sign-in with Google is not set up"); }, async () => ({}));
        assert.equal(result.errorCode, "startFailed");
        assert.match(result.message, /not set up/);
        assert.ok(win.popup.closed);
    } finally {
        win.restore();
    }
    win = oauthWindow();
    try {
        const result = await moqui.oauthPopup(async () => ({ authUrl: "javascript:alert(1)", signInId: "S" }), async () => ({}));
        assert.equal(result.errorCode, "startFailed");
        assert.equal(win.popup.location.href, "");
    } finally {
        win.restore();
    }
});

// windowTask with a form's POST, as the page of a new card uses it: its page says when it is shown, returned or closed
function cardTask(status, options) {
    const cutOffs = [];
    const task = moqui.windowTask({
        name: "taskSpec", channel: "task-spec", waitsForPage: true, pollMs: 5, statusPollMs: 5, status,
        onCutOff: () => cutOffs.push(1),
        start: async () => ({ id: "E1", url: "/window", fields: { entry: "E1", empty: null } }),
        heard: (data, id) => (data.id === id ? { seen: data.seen } : null),
        ends: { blocked: () => "blocked", failed: (message) => "failed " + message, cancelled: () => "cancelled", closed: () => "closed",
            timedOut: () => "timedOut" },
        ...options
    });
    return { task, cutOffs };
}
async function withForm(work) {
    const { submit } = HTMLFormElement.prototype;
    const posted = [];
    HTMLFormElement.prototype.submit = function () {
        posted.push([this.method, this.target, this.getAttribute("action"), ...Array.from(this.elements, (field) => field.name + "=" + field.value)]);
    };
    const win = oauthWindow();
    try {
        await work(win, posted);
        assert.equal(win.listeners.size, 0);
        assert.equal(win.channels.size, 0);
        assert.equal(document.querySelectorAll('form[target="taskSpec"]').length, 0);
    } finally {
        HTMLFormElement.prototype.submit = submit;
        win.restore();
    }
}

test("windowTask posts a form into its window, and asks the status once with what the window's page says of itself", () =>
    withForm(async (win, posted) => {
        const asked = [];
        const { task, cutOffs } = cardTask(async (id, seen) => { asked.push(seen); return seen ? null : asked.includes("returned") ? "done" : null; });
        await waitFor(() => posted.length);
        assert.deepEqual(posted, [["post", "taskSpec", "/window", "entry=E1"]]);
        win.broadcast({ id: "OTHER", seen: "returned" });
        win.broadcast({ id: "E1", seen: "shown" });
        await waitFor(() => asked.length);
        assert.ok(!asked.includes("returned"), "another window's word is not this one's");
        win.broadcast({ id: "E1", seen: "returned" });
        assert.equal(await task, "done");
        assert.equal(asked.filter((seen) => seen === "returned").length, 1);
        assert.deepEqual(cutOffs, []);
    }));

test("windowTask closes its window when the status ends the work, for a task that says so", async () => {
    for (const closes of [true, undefined])
        await withForm(async (win, posted) => {
            const { task } = cardTask(async () => "done", { closes });
            await waitFor(() => posted.length);
            assert.equal(await task, "done");
            assert.equal(!!win.popup.closed, !!closes);
        });
});

test("windowTask tells a window cut off by its page from one the user closed, before the page is there and after", async () => {
    // it reads as closed, then its page says that it is there: cut off, so it is waited for, until close()
    await withForm(async (win, posted) => {
        const asked = [];
        const { task, cutOffs } = cardTask(async (id, seen) => { asked.push(seen); return seen === "closed" ? "ended" : null; });
        await waitFor(() => posted.length);
        win.popup.closed = true;
        await new Promise((resolve) => setTimeout(resolve, 20));
        win.broadcast({ id: "E1", seen: "shown" });
        await waitFor(() => asked.length > 2);
        assert.deepEqual(cutOffs, [1]);
        assert.ok(!asked.includes("closed"));
        task.close();
        assert.equal(await task, "ended");
    });
    // no page ever says so: the user closed it
    await withForm(async (win, posted) => {
        const { task, cutOffs } = cardTask(async (id, seen) => (seen === "closed" ? "ended" : null), { pageWaitMs: 20 });
        await waitFor(() => posted.length);
        win.popup.closed = true;
        assert.equal(await task, "ended");
        assert.deepEqual(cutOffs, []);
    });
    // closed after its page was there for a while; a status that never ends it is asked for closedWaitMs
    await withForm(async (win, posted) => {
        const { task, cutOffs } = cardTask(async () => null, { cutOffMs: 0, closedWaitMs: 20 });
        await waitFor(() => posted.length);
        win.broadcast({ id: "E1", seen: "shown" });
        win.popup.closed = true;
        assert.equal(await task, "closed");
        assert.deepEqual(cutOffs, []);
    });
});

test("a notification listener unregisters by its handle or by topic and function, and the last one unsubscribes", () => {
    const saved = Object.getOwnPropertyDescriptor(globalThis, "WebSocket");
    const sockets = [];
    function FakeSocket(url) { this.url = url; this.readyState = 0; this.sent = []; sockets.push(this); }
    FakeSocket.prototype.send = function (text) { this.sent.push(text); };
    Object.assign(FakeSocket, { CONNECTING: 0, OPEN: 1, CLOSING: 2, CLOSED: 3 });
    Object.defineProperty(globalThis, "WebSocket", { value: FakeSocket, configurable: true, writable: true });
    try {
        const client = new moqui.NotificationClient("ws://erp.example.com/notws");
        const seen = [];
        const first = (message) => seen.push("first " + message.title);
        const second = (message) => seen.push("second " + message.title);
        const unregisterFirst = client.registerListener("orders", first);
        client.registerListener("orders", second);
        assert.equal(typeof unregisterFirst, "function");
        const socket = sockets[0];
        socket.readyState = 1;
        socket.onopen();
        assert.deepEqual(socket.sent, ["subscribe:orders"]);
        const deliver = (title) => socket.onmessage({ data: JSON.stringify({ topic: "orders", title }) });
        deliver("one");
        assert.deepEqual(seen, ["first one", "second one"]);
        // by the handle; a second call finds nothing
        assert.equal(unregisterFirst(), true);
        assert.equal(unregisterFirst(), false);
        deliver("two");
        assert.deepEqual(seen.slice(2), ["second two"]);
        assert.deepEqual(socket.sent, ["subscribe:orders"], "the topic still has a listener");
        // by topic and function: the last one gone, the socket stops asking for the topic
        assert.equal(client.unregisterListener("orders", second), true);
        assert.deepEqual(socket.sent, ["subscribe:orders", "unsubscribe:orders"]);
        assert.equal(client.topicListeners.orders, undefined);
        deliver("three");
        assert.equal(seen.length, 3);
        // a listener that unregisters itself while called: the others of the message still get it
        const once = client.registerListener("ALL", (message) => { seen.push("once " + message.title); once(); });
        client.registerListener("ALL", (message) => seen.push("all " + message.title));
        deliver("four");
        deliver("five");
        assert.deepEqual(seen.slice(3), ["once four", "all four", "all five"]);
        // the display listener (no callback) too
        client.registerListener("alerts");
        assert.equal(client.unregisterListener("alerts"), true);
        assert.equal(client.unregisterListener("nothing", first), false);
    } finally {
        if (saved) Object.defineProperty(globalThis, "WebSocket", saved);
        else delete globalThis.WebSocket;
    }
});

test("a notification client tells its listeners when the socket opens and closes, and reopens at once back online", () => {
    const saved = Object.getOwnPropertyDescriptor(globalThis, "WebSocket");
    const savedAdd = globalThis.addEventListener;
    const sockets = [];
    const windowListeners = {};
    function FakeSocket(url) { this.url = url; this.readyState = 0; this.sent = []; sockets.push(this); }
    FakeSocket.prototype.send = function (text) { this.sent.push(text); };
    Object.assign(FakeSocket, { CONNECTING: 0, OPEN: 1, CLOSING: 2, CLOSED: 3 });
    Object.defineProperty(globalThis, "WebSocket", { value: FakeSocket, configurable: true, writable: true });
    globalThis.addEventListener = (name, fn) => { (windowListeners[name] = windowListeners[name] || []).push(fn); };
    const timers = [];
    const savedTimeout = globalThis.setTimeout;
    globalThis.setTimeout = (fn, ms) => { timers.push(ms); return 0; };
    // The library logs a state listener that throws. That log is the point of the catch, and the page treats
    // console.error as a problem, so the test keeps the log quiet and checks that the other listener still ran.
    const savedError = console.error;
    console.error = () => {};
    try {
        const client = new moqui.NotificationClient("ws://erp.example.com/notws");
        const states = [];
        const off = client.onState((state) => states.push(state));
        client.onState(() => { throw new Error("a listener that fails stops no other"); });
        // online before any socket: nothing to reopen
        windowListeners.online.forEach((fn) => fn());
        assert.equal(sockets.length, 0);
        client.registerListener("orders", () => {});
        const first = sockets[0];
        first.readyState = 1;
        first.onopen();
        assert.equal(client.isOpen(), true);
        first.readyState = 3;
        first.onclose();
        assert.deepEqual(states, ["open", "closed"]);
        assert.deepEqual(timers, [30000], "the usual reopen waits");
        // used up its tries: back online opens it at once, with the tries counted again
        client.tryReopenCount = 6;
        client.tryReopen();
        assert.equal(sockets.length, 1);
        windowListeners.online.forEach((fn) => fn());
        assert.equal(sockets.length, 2);
        assert.equal(client.tryReopenCount, 1);
        sockets[1].readyState = 1;
        sockets[1].onopen();
        assert.deepEqual(sockets[1].sent, ["subscribe:orders"]);
        assert.deepEqual(states, ["open", "closed", "open"]);
        // the old socket closing late is not the client's state
        first.onclose();
        assert.deepEqual(states, ["open", "closed", "open"]);
        // renewed, as somebody signed in again: "closed" is told before the new socket is there, once, and nothing more is heard of the old one
        const old = sockets[1];
        old.close = () => { old.readyState = 2; };
        const heardWith = [];
        const offRenew = client.onState((state) => heardWith.push(state + " " + sockets.length));
        client.renew();
        assert.equal(sockets.length, 3);
        old.onclose();
        old.onopen();
        sockets[2].readyState = 1;
        sockets[2].onopen();
        assert.deepEqual(heardWith, ["closed 2", "open 3"]);
        assert.deepEqual(sockets[2].sent, ["subscribe:orders"]);
        // one that had closed is not told of twice
        sockets[2].close = () => {};
        sockets[2].readyState = 3;
        sockets[2].onclose();
        client.renew();
        assert.deepEqual(heardWith, ["closed 2", "open 3", "closed 3"]);
        assert.equal(sockets.length, 4);
        offRenew();
        assert.equal(states.length, 6);
        off();
        sockets[3].onclose();
        assert.equal(states.length, 6);
    } finally {
        if (saved) Object.defineProperty(globalThis, "WebSocket", saved);
        else delete globalThis.WebSocket;
        if (savedAdd) globalThis.addEventListener = savedAdd; else delete globalThis.addEventListener;
        globalThis.setTimeout = savedTimeout;
        console.error = savedError;
    }
});

test("a notification client sends JSON when open, and keeps what is sent while closed for the next open", () => {
    const saved = Object.getOwnPropertyDescriptor(globalThis, "WebSocket");
    const sockets = [];
    function FakeSocket(url) { this.url = url; this.readyState = 0; this.sent = []; sockets.push(this); }
    FakeSocket.prototype.send = function (text) { this.sent.push(text); };
    Object.assign(FakeSocket, { CONNECTING: 0, OPEN: 1, CLOSING: 2, CLOSED: 3 });
    Object.defineProperty(globalThis, "WebSocket", { value: FakeSocket, configurable: true, writable: true });
    const savedTimeout = globalThis.setTimeout;
    globalThis.setTimeout = () => 0;
    try {
        const client = new moqui.NotificationClient("ws://erp.example.com/notws");
        // the first send without a socket opens one, and waits for it
        assert.equal(client.send({ collab: "join", doc: "WikiPage:1" }), false);
        assert.equal(sockets.length, 1);
        client.registerListener("collab:WikiPage:1", () => {});
        assert.equal(client.send({ collab: "update", id: 1 }), false);
        const first = sockets[0];
        first.readyState = 1;
        // the subscribe first, then what waited, in order
        first.onopen();
        assert.deepEqual(first.sent, ["subscribe:collab:WikiPage:1", '{"collab":"join","doc":"WikiPage:1"}', '{"collab":"update","id":1}']);
        assert.equal(client.sendQueue.length, 0);
        assert.equal(client.send({ collab: "leave" }), true);
        assert.equal(first.sent[3], '{"collab":"leave"}');
        // closed: it waits again, at most 200, the oldest dropped
        first.readyState = 3;
        first.onclose();
        for (let i = 0; i < 205; i++) client.send({ n: i });
        assert.equal(client.sendQueue.length, 200);
        assert.equal(client.sendQueue[0], '{"n":5}');
        assert.equal(sockets.length, 1, "a socket that was made reopens by its own retry");
        client.tryReopen();
        sockets[1].readyState = 1;
        sockets[1].onopen();
        assert.equal(sockets[1].sent.length, 201);
        assert.equal(sockets[1].sent[200], '{"n":204}');
    } finally {
        if (saved) Object.defineProperty(globalThis, "WebSocket", saved);
        else delete globalThis.WebSocket;
        globalThis.setTimeout = savedTimeout;
    }
});

test("a notification client in the desktop client uses the host's socket, with no WebSocket of its own", () => {
    const saved = Object.getOwnPropertyDescriptor(globalThis, "WebSocket");
    // no browser socket at all: the page of a desktop client cannot open one to its server
    Object.defineProperty(globalThis, "WebSocket", { value: () => { throw new Error("no page socket"); }, configurable: true, writable: true });
    const savedTimeout = globalThis.setTimeout;
    globalThis.setTimeout = () => 0;
    const opened = [];
    globalThis.moquiDesktop = {
        socket(url) {
            const socket = { url, readyState: 0, sent: [], send(text) { this.sent.push(text); }, close() { this.readyState = 3; } };
            opened.push(socket);
            return socket;
        }
    };
    try {
        const client = new moqui.NotificationClient("ws://moqui-shell.localhost/notws");
        const heard = [];
        client.registerListener("shellCounts", (message) => heard.push(message.counts));
        assert.equal(opened.length, 1);
        assert.equal(opened[0].url, "ws://moqui-shell.localhost/notws");
        assert.equal(client.isOpen(), false);
        opened[0].readyState = 1;
        opened[0].onopen();
        assert.equal(client.isOpen(), true);
        assert.deepEqual(opened[0].sent, ["subscribe:shellCounts"]);
        opened[0].onmessage({ data: '{"topic":"shellCounts","counts":{"chat":2}}' });
        assert.deepEqual(heard, [{ chat: 2 }]);
        client.registerListener("chatRoom:R1", () => {});
        assert.equal(opened[0].sent[1], "subscribe:chatRoom:R1");
        // closed by the host: the page reopens as it would a browser socket, through the host again
        opened[0].readyState = 3;
        opened[0].onclose();
        client.tryReopen();
        assert.equal(opened.length, 2);
    } finally {
        delete globalThis.moquiDesktop;
        if (saved) Object.defineProperty(globalThis, "WebSocket", saved);
        else delete globalThis.WebSocket;
        globalThis.setTimeout = savedTimeout;
    }
});

test("storage keys are under the storage scope only when one is set", () => {
    const saved = moqui.storageScope;
    try {
        moqui.storageScope = "";
        assert.equal(moqui.scopedKey("moqui.chat.outbox.U1"), "moqui.chat.outbox.U1");
        moqui.storageScope = "erp.example.com-0123abcd";
        assert.equal(moqui.scopedKey("moqui.chat.outbox.U1"), "erp.example.com-0123abcd:moqui.chat.outbox.U1");
        // none set here: the desktop host's, read at each use, so a scope the host sets after the page loads still counts
        moqui.storageScope = null;
        assert.equal(moqui.scopedKey("k"), "k");
        globalThis.moquiDesktop = { storageScope: "other.example.com-4567" };
        assert.equal(moqui.scopedKey("k"), "other.example.com-4567:k");
    } finally {
        delete globalThis.moquiDesktop;
        moqui.storageScope = saved;
    }
});

test("an app around the page (window.moquiDesktop) gets the notifications and the saved files, and a browser keeps its own", async () => {
    const calls = [];
    const savedAnchorClick = HTMLAnchorElement.prototype.click;
    const savedCreate = URL.createObjectURL;
    const savedRevoke = URL.revokeObjectURL;
    const shown = [];
    globalThis.moquiDesktop = {
        notify: (options) => calls.push(["notify", options]),
        saveFile: (file) => calls.push(["saveFile", file])
    };
    try {
        let fellBack = false;
        moqui.notifyNotification({ title: "New mail", link: "/qapps/comms/Inbox", notificationMessageId: "M1" }, () => { fellBack = true; });
        moqui.notifyNotification({ title: "Topic only", topic: "chat" }, () => { fellBack = true; });
        assert.ok(!fellBack, "no page toast when the app shows it");
        assert.deepEqual(calls.slice(0, 2), [
            ["notify", { title: "New mail", link: "/qapps/comms/Inbox", tag: "M1" }],
            ["notify", { title: "Topic only", link: null, tag: "chat" }]
        ]);
        moqui.downloadData("a,b\n", "x.csv", "text/csv");
        assert.equal(calls[2][0], "saveFile");
        assert.equal(calls[2][1].name, "x.csv");
        assert.equal(await calls[2][1].blob.text(), "a,b\n");
        assert.equal(calls[2][1].blob.type, "text/csv");

        // without the app: a download link, and the fallback while notifications are not allowed
        delete globalThis.moquiDesktop;
        URL.createObjectURL = () => "blob:fixture";
        URL.revokeObjectURL = () => {};
        HTMLAnchorElement.prototype.click = function () { shown.push([this.download, this.href]); };
        moqui.saveBlob("y.txt", new Blob(["y"]));
        assert.deepEqual(shown, [["y.txt", "blob:fixture"]]);
        if (!globalThis.Notification || Notification.permission !== "granted") {
            moqui.notifyNotification({ title: "Plain" }, () => { fellBack = true; });
            assert.ok(fellBack);
        }
    } finally {
        delete globalThis.moquiDesktop;
        HTMLAnchorElement.prototype.click = savedAnchorClick;
        URL.createObjectURL = savedCreate;
        URL.revokeObjectURL = savedRevoke;
    }
});

// A tab of its own for userId (a user signed in there): the same origin's storage, another page's script.
const openTab = (frames, scope, userId) => new Promise((resolve, reject) => {
    const frame = document.createElement("iframe");
    frames.push(frame);
    document.body.appendChild(frame);
    const script = frame.contentDocument.createElement("script");
    script.onload = () => {
        const lib = frame.contentWindow.moqui;
        lib.storageScope = scope;
        lib.claimUnsent(userId);
        lib.drafts.ready().then(() => resolve(lib), reject);
    };
    script.onerror = () => reject(new Error("MoquiLib.js did not load in the second tab"));
    script.src = new URL("/js/MoquiLib.js", location.href).href;
    frame.contentDocument.head.appendChild(script);
});
const dropScope = async (scope) => {
    moqui.removeUnsent();
    await moqui.draftSeal.forget();
    [localStorage, sessionStorage].forEach((storage) => Object.keys(storage).filter((key) => key.startsWith(scope + ":")).forEach((key) => storage.removeItem(key)));
};

test("drafts: this browser's storage under the scope on the web, sealed", async () => {
    const savedScope = moqui.storageScope;
    delete globalThis.moquiDesktop;
    const reread = async () => { moqui.drafts.cache = null; moqui.drafts.loading = null; await moqui.drafts.ready(); };
    try {
        moqui.storageScope = "s1";
        // one that names no user is nobody's: never shown, and removed
        localStorage.setItem("s1:boss.chat.draft.R0", "<p>older</p>");
        assert.equal(await moqui.drafts.put("boss.chat.draft.R9", "x"), false, "a page with no user keeps none");
        moqui.claimUnsent("ANN");
        await reread();
        assert.equal(moqui.drafts.get("boss.chat.draft.R0"), null);
        assert.equal(localStorage.getItem("s1:boss.chat.draft.R0"), null);
        assert.equal(await moqui.drafts.put("ironstone.compose.t1", "{\"a\":1}"), true);
        const stored = localStorage.getItem("s1:ironstone.compose.t1");
        assert.ok(moqui.draftSeal.isSealed(stored) && !stored.includes("a\\\":1"), stored);
        assert.equal(moqui.drafts.get("ironstone.compose.t1"), "{\"a\":1}");
        assert.deepEqual(moqui.drafts.keys("ironstone.compose."), ["ironstone.compose.t1"]);
        assert.deepEqual(moqui.drafts.files("ironstone.compose.t1"), []);
        // the next page opens it again
        await reread();
        assert.equal(moqui.drafts.get("ironstone.compose.t1"), "{\"a\":1}");
        // the last of two writes stands, whichever is sealed first
        await Promise.all([moqui.drafts.put("ironstone.compose.t1", "one"), moqui.drafts.put("ironstone.compose.t1", "two")]);
        await reread();
        assert.equal(moqui.drafts.get("ironstone.compose.t1"), "two");
        await moqui.drafts.put("ironstone.compose.t1", "");
        assert.equal(localStorage.getItem("s1:ironstone.compose.t1"), null, "an empty draft is removed");
        const late = moqui.drafts.put("ironstone.compose.t2", "x");
        await moqui.drafts.remove("ironstone.compose.t2");
        await late;
        assert.equal(moqui.drafts.get("ironstone.compose.t2"), null);
        assert.equal(localStorage.getItem("s1:ironstone.compose.t2"), null, "a write sealed after the removal is not kept");
        assert.equal(await moqui.drafts.saveFile(new Blob(["x"])), null, "no files kept on the web");
        assert.equal(moqui.hostOutbox(), null);
        const local = moqui.drafts.local;
        try {
            moqui.drafts.local = () => ({setItem() { throw new Error("quota exceeded"); }});
            assert.equal(await moqui.drafts.put("ironstone.compose.t1", "lost"), false, "a refused write is not reported as saved");
            moqui.drafts.local = () => null;
            assert.equal(await moqui.drafts.put("ironstone.compose.t1", "lost"), false, "unavailable storage is not a successful save");
        } finally { moqui.drafts.local = local; }
    } finally {
        await dropScope("s1");
        moqui.storageScope = savedScope;
    }
});

test("drafts: one is removed only when the key at hand does not open it, never when the key is out of reach", async () => {
    const savedScope = moqui.storageScope, seal = moqui.draftSeal, key = seal.key, retries = seal.RETRIES_MS;
    delete globalThis.moquiDesktop;
    const R1 = "s4:boss.chat.draft.R1", R2 = "s4:boss.chat.draft.R2";
    const reload = () => { moqui.drafts.cache = null; moqui.drafts.loading = null; seal.making = null; };
    try {
        moqui.storageScope = "s4";
        moqui.claimUnsent("ANN");
        seal.RETRIES_MS = [5, 5];
        reload();
        assert.equal(await moqui.drafts.put("boss.chat.draft.R1", "kept"), true);
        const stored = localStorage.getItem(R1);
        // IndexedDB fails for longer than the page waits
        reload();
        let asked = 0;
        seal.key = () => { asked++; return Promise.reject(new Error("indexedDB.open failed")); };
        await moqui.drafts.ready();
        assert.equal(localStorage.getItem(R1), stored, "not removed for want of the key");
        assert.equal(asked, 3, "asked again before giving up");
        assert.equal(moqui.drafts.get("boss.chat.draft.R1"), null);
        assert.equal(await moqui.drafts.put("boss.chat.draft.R2", "x"), false, "and none is reported kept");
        // the next one that asks for the drafts has it
        seal.key = key;
        await moqui.drafts.ready();
        assert.equal(moqui.drafts.get("boss.chat.draft.R1"), "kept");
        // it fails once: the same load gets it
        reload();
        seal.key = () => { seal.key = key; return Promise.reject(new Error("indexedDB.open failed")); };
        await moqui.drafts.ready();
        assert.equal(moqui.drafts.get("boss.chat.draft.R1"), "kept");
        // the key at hand is another: nothing will open it
        await seal.request(indexedDB.deleteDatabase(seal.dbName()));
        reload();
        await moqui.drafts.put("boss.chat.draft.R2", "with the new key");
        reload();
        await moqui.drafts.ready();
        assert.equal(localStorage.getItem(R1), null, "removed");
        assert.equal(moqui.drafts.get("boss.chat.draft.R1"), null);
        assert.equal(moqui.drafts.get("boss.chat.draft.R2"), "with the new key");
        assert.ok(localStorage.getItem(R2));
    } finally {
        seal.key = key;
        seal.RETRIES_MS = retries;
        await dropScope("s4");
        moqui.storageScope = savedScope;
    }
});

test("drafts: a tab left open over a sign-out in another keeps none, and once its user is back seals with a key that is still there", async () => {
    const savedScope = moqui.storageScope, frames = [], R1 = "boss.chat.draft.R1";
    delete globalThis.moquiDesktop;
    try {
        moqui.storageScope = "s5";
        moqui.claimUnsent("ANN");
        moqui.drafts.cache = null; moqui.drafts.loading = null; moqui.draftSeal.making = null;
        assert.equal(await moqui.drafts.put(R1, "before"), true);
        const other = await openTab(frames, "s5", "ANN");
        assert.equal(other.drafts.get(R1), "before", "the tabs share the key");
        await other.forgetUnsent();
        assert.equal(localStorage.getItem("s5:" + R1), null);
        assert.equal(await moqui.drafts.put(R1, "signed out"), false);
        assert.equal(localStorage.getItem("s5:" + R1), null, "nothing is kept after a sign-out");
        await openTab(frames, "s5", "ANN");
        assert.equal(await moqui.drafts.put(R1, "after"), true);
        const next = await openTab(frames, "s5", "ANN");
        assert.equal(next.drafts.get(R1), "after", "what was reported kept is there after a reload");
    } finally {
        frames.forEach((frame) => frame.remove());
        await dropScope("s5");
        moqui.storageScope = savedScope;
    }
});

// v5.0.0-14.3.1
test("drafts: what one user wrote never reaches the next, from a tab left open, from one that closes, or from the storage", async () => {
    const savedScope = moqui.storageScope, frames = [], room = (id) => "boss.chat.draft." + id;
    delete globalThis.moquiDesktop;
    const kept = () => Object.keys(localStorage).filter((key) => key.startsWith("s7:" + room(""))).map((key) => key.slice(("s7:" + room("")).length)).sort();
    try {
        moqui.storageScope = "s7";
        const signsOut = await openTab(frames, "s7", "ANN"), leftOpen = await openTab(frames, "s7", "ANN");
        const leftOpenWindow = frames[1].contentWindow;
        assert.equal(await leftOpen.drafts.put(room("R1"), "ann's"), true, "the control: it is kept while she is signed in");
        await signsOut.forgetUnsent();
        const bob = await openTab(frames, "s7", "BOB");
        assert.equal(await bob.drafts.put(room("R2"), "bob's"), true);
        // Ann's other tab saves, and closes (as Compose does at pagehide), and clears a draft of the same name as Bob's
        assert.equal(await leftOpen.drafts.put(room("R1"), "ann's again"), false);
        let closing = null;
        leftOpenWindow.addEventListener("pagehide", () => { closing = leftOpen.drafts.put(room("R1"), "ann's last words"); });
        leftOpenWindow.dispatchEvent(new Event("pagehide"));
        assert.equal(await closing, false);
        await leftOpen.drafts.remove(room("R2"));
        // it reads its drafts again: Bob's are neither shown nor removed
        leftOpen.drafts.cache = null; leftOpen.drafts.loading = null;
        await leftOpen.drafts.ready();
        assert.equal(leftOpen.drafts.get(room("R2")), null);
        assert.deepEqual(kept(), ["R2"]);
        // records of Ann's that are there all the same, whatever wrote them: sealed with the browser's key, in the clear, of no one
        localStorage.setItem("s7:" + room("R3"), await leftOpen.draftSeal.seal("ann's, sealed"));
        localStorage.setItem("s7:" + room("R4"), JSON.stringify({ v: 1, user: "ANN", text: "ann's, clear" }));
        localStorage.setItem("s7:" + room("R5"), "of no one");
        const next = await openTab(frames, "s7", "BOB");
        assert.deepEqual(["R2", "R3", "R4", "R5"].map((id) => next.drafts.get(room(id))), ["bob's", null, null, null]);
        assert.deepEqual(kept(), ["R2"], "and they are gone");
    } finally {
        frames.forEach((frame) => frame.remove());
        await dropScope("s7");
        moqui.storageScope = savedScope;
    }
});

test("drafts: over plain http a tab's drafts name their user too, so the next user of the tab does not see them", async () => {
    const savedScope = moqui.storageScope, able = moqui.draftSeal.able, key = "boss.chat.draft.R1";
    delete globalThis.moquiDesktop;
    try {
        moqui.storageScope = "s8";
        moqui.draftSeal.able = () => false;
        moqui.claimUnsent("ANN");
        assert.equal(await moqui.drafts.put(key, "ann's"), true);
        const reload = async () => { moqui.drafts.cache = null; moqui.drafts.loading = null; await moqui.drafts.ready(); };
        await reload();
        assert.equal(moqui.drafts.get(key), "ann's");
        // Bob signed in from another tab, and this one loads again as his
        localStorage.setItem("s8:moqui.unsent.user", "BOB");
        moqui.claimUnsent("BOB");
        await reload();
        assert.equal(moqui.drafts.get(key), null);
        assert.equal(sessionStorage.getItem("s8:" + key), null);
    } finally {
        moqui.draftSeal.able = able;
        await dropScope("s8");
        moqui.storageScope = savedScope;
    }
});

// v5.0.0-14.3.1 (docs/security/proofs/V14-Data-Protection.md)
test("a sign-out removes the drafts and the unsent messages of this browser, and so does another user's sign-in", async () => {
    const savedScope = moqui.storageScope;
    delete globalThis.moquiDesktop;
    try {
        moqui.storageScope = "s2";
        moqui.drafts.cache = null; moqui.drafts.loading = null;
        const write = async () => {
            await moqui.drafts.put("boss.chat.draft.R1", "<p>not sent</p>");
            for (const ref of ["c1", "c2"]) localStorage.setItem("s2:moqui.chat.outbox.ANN/" + ref, await moqui.sealUnsent("a message"));
        };
        localStorage.setItem("s2:moqui.crypto.device.ANN", "a key's place");
        localStorage.setItem("s3:boss.chat.draft.R1", "another server's");
        moqui.claimUnsent("ANN");
        await write();
        assert.equal(await moqui.drafts.put("home.photos.copies", "[]"), true);
        assert.equal(moqui.unsentCount(), 3, "a page's own note is nothing unsent");
        // the same user again, after a session that ended on its own: all still there
        moqui.claimUnsent("ANN");
        assert.equal(moqui.unsentCount(), 3);
        // another user: the first one's go, this one's own outbox stays
        localStorage.setItem("s2:moqui.chat.outbox.BOB/b1", "bob's");
        moqui.claimUnsent("BOB");
        assert.equal(moqui.unsentCount(), 1);
        assert.equal(localStorage.getItem("s2:boss.chat.draft.R1"), null);
        assert.equal(localStorage.getItem("s2:moqui.chat.outbox.ANN/c1"), null);
        assert.equal(localStorage.getItem("s2:home.photos.copies"), null);
        assert.equal(moqui.drafts.get("boss.chat.draft.R1"), null);
        // the sign-out
        await write();
        await moqui.forgetUnsent();
        assert.equal(moqui.unsentCount(), 0);
        assert.equal(await moqui.drafts.put("boss.chat.draft.R1", "late"), false, "nothing is kept after it");
        assert.equal(moqui.unsentCount(), 0);
        assert.equal(localStorage.getItem("s2:moqui.crypto.device.ANN"), "a key's place", "the chat keys stay");
        assert.equal(localStorage.getItem("s3:boss.chat.draft.R1"), "another server's", "other scopes stay");
    } finally {
        moqui.removeUnsent();
        ["s2:moqui.crypto.device.ANN", "s3:boss.chat.draft.R1", "s2:moqui.unsent.user", "s2:moqui.drafts.turn"].forEach((key) => localStorage.removeItem(key));
        moqui.storageScope = savedScope;
    }
});

test("drafts: the desktop client's store, with this browser's drafts dropped", async () => {
    const savedScope = moqui.storageScope;
    const kept = new Map([["ironstone.compose.x", { value: "{\"newer\":true}", files: [] }]]);
    const calls = [];
    const host = {
        list: (prefix) => Promise.resolve(Array.from(kept.entries()).filter(([key]) => key.indexOf(prefix) === 0)
            .map(([key, draft]) => ({ key, value: draft.value, files: draft.files, updatedMs: 1000 }))),
        put: (key, value, files) => {
            if (key === "ironstone.compose.big") return Promise.reject(new Error("The draft is too large to keep"));
            calls.push(["put", key]);
            kept.set(key, { value, files: files || [] });
            return Promise.resolve();
        },
        remove: (key) => { calls.push(["remove", key]); return Promise.resolve(kept.delete(key)); },
        saveFile: (file, name) => Promise.resolve("ab12-" + name)
    };
    try {
        moqui.storageScope = null;
        globalThis.moquiDesktop = { storageScope: "acct1", drafts: host, outbox: { add() {} } };
        moqui.drafts.cache = null;
        moqui.drafts.loading = null;
        localStorage.setItem("acct1:boss.chat.draft.R1", "<p>old</p>");
        localStorage.setItem("acct1:ironstone.compose.x", "{\"older\":true}");
        localStorage.setItem("acct2:boss.chat.draft.R9", "another account's");
        // before the host's drafts are read: nothing (the callers wait for ready), never this browser's stale copy
        assert.equal(moqui.drafts.get("boss.chat.draft.R1"), null);
        assert.deepEqual(moqui.drafts.keys("boss.chat.draft."), []);
        // SEC-CLI-81: on the apps' one origin another server's page may have written this account's draft keys, so what
        // this browser kept is dropped, never moved into the host where Compose would show it as the user's own
        localStorage.setItem("acct1:ironstone.compose.n", JSON.stringify({ at: Date.now() + 1000 }));
        assert.ok(moqui.hostOutbox(), "the host's outbox");
        const warn = console.warn;
        const warned = [];
        console.warn = (...args) => warned.push(String(args[0]));
        try { await moqui.drafts.ready(); } finally { console.warn = warn; }
        assert.equal(warned.length, 1);
        assert.ok(warned[0].includes("boss.chat.draft.R1") && warned[0].includes("ironstone.compose.n"), warned[0]);
        assert.equal(kept.get("boss.chat.draft.R1"), undefined, "not moved into the host");
        assert.equal(kept.get("ironstone.compose.x").value, "{\"newer\":true}", "the host's own is kept");
        assert.equal(localStorage.getItem("acct1:boss.chat.draft.R1"), null);
        assert.equal(localStorage.getItem("acct1:ironstone.compose.x"), null);
        assert.equal(localStorage.getItem("acct1:ironstone.compose.n"), null);
        assert.equal(localStorage.getItem("acct2:boss.chat.draft.R9"), "another account's", "other scopes stay");
        assert.deepEqual(calls, [], "nothing put into the host");
        // read once
        assert.equal(moqui.drafts.ready(), moqui.drafts.loading);
        // the user's own drafts go to the host
        assert.equal(await moqui.drafts.put("boss.chat.draft.R1", "<p>old</p>"), true);
        // through the host from now on
        assert.equal(moqui.drafts.get("boss.chat.draft.R1"), "<p>old</p>");
        assert.equal(await moqui.drafts.put("ironstone.compose.y", "{}", ["ab12-a.txt"]), true);
        assert.deepEqual(kept.get("ironstone.compose.y"), { value: "{}", files: ["ab12-a.txt"] });
        assert.deepEqual(moqui.drafts.files("ironstone.compose.y"), ["ab12-a.txt"]);
        assert.deepEqual(moqui.drafts.keys("ironstone.compose.").sort(), ["ironstone.compose.x", "ironstone.compose.y"]);
        assert.equal(localStorage.getItem("acct1:ironstone.compose.y"), null, "not in this browser");
        const put = host.put, remove = host.remove;
        try {
            const pending = [];
            host.put = () => new Promise((resolve, reject) => pending.push({resolve, reject}));
            const first = moqui.drafts.put("boss.chat.draft.R2", "first text");
            assert.equal(moqui.drafts.get("boss.chat.draft.R2"), "first text", "chat can read its write before host persistence");
            assert.ok(moqui.drafts.keys("boss.chat.draft.").includes("boss.chat.draft.R2"), "the synchronous draft-change event sees the new key");
            const latest = moqui.drafts.put("boss.chat.draft.R2", "latest text");
            await Promise.resolve();
            pending[0].reject(new Error("storage full"));
            assert.equal(await first, false, "a refused host write is not reported as saved");
            assert.equal(moqui.drafts.get("boss.chat.draft.R2"), "latest text", "a late failure cannot roll back newer UI text");
            pending[1].reject(new Error("storage full"));
            assert.equal(await latest, false);
            assert.equal(moqui.drafts.get("boss.chat.draft.R2"), "latest text", "unsaved text stays in memory for recovery");
            host.remove = () => new Promise((resolve, reject) => pending.push({resolve, reject}));
            const removed = moqui.drafts.remove("boss.chat.draft.R2");
            assert.equal(moqui.drafts.get("boss.chat.draft.R2"), null, "clearing is visible before the host answers");
            assert.ok(!moqui.drafts.keys("boss.chat.draft.").includes("boss.chat.draft.R2"));
            host.put = put;
            assert.equal(await moqui.drafts.put("boss.chat.draft.R2", "new draft after clearing"), true);
            pending[2].reject(new Error("host unavailable"));
            assert.equal(await removed, false, "a refused removal is reported truthfully");
            assert.equal(moqui.drafts.get("boss.chat.draft.R2"), "new draft after clearing", "a late removal cannot erase newer text");
        } finally { host.put = put; host.remove = remove; }
        await moqui.drafts.remove("boss.chat.draft.R2");
        await moqui.drafts.remove("ironstone.compose.y");
        assert.equal(kept.has("ironstone.compose.y"), false);
        assert.equal(moqui.drafts.get("ironstone.compose.y"), null);
        assert.equal(await moqui.drafts.saveFile(new File(["x"], "a.txt")), "ab12-a.txt");
    } finally {
        delete globalThis.moquiDesktop;
        moqui.storageScope = savedScope;
        moqui.drafts.cache = null;
        moqui.drafts.loading = null;
        ["acct1:boss.chat.draft.R1", "acct1:ironstone.compose.x", "acct2:boss.chat.draft.R9", "acct1:ironstone.compose.big",
            "acct1:ironstone.compose.n"].forEach((key) => localStorage.removeItem(key));
    }
});

test("the desktop client's connection follows its host's answers, and the web never goes offline", async () => {
    const headers = (mark) => ({ get: (name) => (mark && name === "X-Moqui-Offline" ? mark : null) });
    const heard = [];
    const off = moqui.onConnection((offline) => heard.push(offline));
    const realFetch = globalThis.fetch;
    try {
        // the web: no host outbox, so no answer or failure makes it offline
        delete globalThis.moquiDesktop;
        moqui.noteAnswer(502, headers("unreachable"));
        moqui.noteAnswer(200, headers("1"));
        moqui.noteAnswer(0, null);
        assert.equal(moqui.connection.offline, false);
        assert.equal(moqui.unreachable({ status: 502, headers: headers("unreachable") }), false);
        assert.equal(moqui.unreachable({ status: 0 }), false);
        assert.deepEqual(heard, []);
        // the desktop client: the host's answer from the store, its own marked 502, or none is offline; the server's own
        // answer, a 502 or 504 of the server's too, is online
        globalThis.moquiDesktop = { outbox: { add() {} } };
        moqui.noteAnswer(200, headers("1"));
        assert.equal(moqui.connection.offline, true);
        moqui.noteAnswer(502, headers("unreachable"));
        assert.equal(moqui.connection.offline, true);
        moqui.noteAnswer(502, headers(null));
        assert.equal(moqui.connection.offline, false, "a 502 of the server's (a proxy, a transition) is the server there");
        moqui.noteAnswer(0, null);
        moqui.noteAnswer(504, headers(null));
        assert.deepEqual(heard, [true, false, true, false], "each change heard once");
        // the server answering on a local address, its name out of reach (X-Moqui-Path: lan), and by its name again
        moqui.noteAnswer(200, { get: (name) => (name === "X-Moqui-Path" ? "lan" : null) });
        assert.equal(moqui.connection.lan, true);
        assert.equal(moqui.connection.offline, false);
        moqui.noteAnswer(200, headers(null));
        assert.equal(moqui.connection.lan, false);
        assert.equal(moqui.unreachable({ status: 502, headers: headers("unreachable") }), true);
        assert.equal(moqui.unreachable({ status: 502, headers: headers(null) }), false);
        assert.equal(moqui.unreachable({ status: 504 }), false);
        assert.equal(moqui.unreachable({ status: 0 }), true);
        assert.equal(moqui.unreachable({ status: 0, aborted: true }), false);
        // through moqui.request: the host's offline answer, the server's, the host's marked 502 (kept on the error), none
        globalThis.fetch = () => Promise.resolve(new Response("{\"a\":1}", { status: 200, headers: { "X-Moqui-Offline": "1" } }));
        const answer = await moqui.request("/apps/x/chatData");
        assert.equal(answer.json.a, 1);
        assert.equal(moqui.connection.offline, true);
        globalThis.fetch = () => Promise.resolve(new Response("{}", { status: 200 }));
        await moqui.request("/apps/x/chatData");
        assert.equal(moqui.connection.offline, false);
        globalThis.fetch = () => Promise.resolve(new Response("The server could not be reached", { status: 502, headers: { "X-Moqui-Offline": "unreachable" } }));
        await assert.rejects(moqui.request("/apps/x/send"), (err) => moqui.unreachable(err));
        assert.equal(moqui.connection.offline, true);
        globalThis.fetch = () => Promise.resolve(new Response("Bad gateway", { status: 502 }));
        await assert.rejects(moqui.request("/apps/x/send"), (err) => !moqui.unreachable(err));
        assert.equal(moqui.connection.offline, false);
        globalThis.fetch = () => Promise.reject(new TypeError("Failed to fetch"));
        await assert.rejects(moqui.request("/apps/x/chatData"), (err) => err.status === 0);
        assert.equal(moqui.connection.offline, true);
        // the host gone (another page of the web): not offline
        delete globalThis.moquiDesktop;
        moqui.setOffline(true);
        assert.equal(moqui.connection.offline, false);
    } finally {
        off();
        globalThis.fetch = realFetch;
        delete globalThis.moquiDesktop;
        moqui.connection.offline = false;
    }
});

test("moqui.t is the text in the page's catalog, else the text itself, with its {name} filled from values", () => {
    // no MoquiL10n on this page: the text as written, and a value given anything
    assert.equal(moqui.t("Open"), "Open");
    assert.equal(moqui.t(null), null);
    assert.equal(moqui.t("{count} members", { count: 3 }), "3 members");
    const catalog = { Open: "Abrir", "{count} members": "{count} miembros", "Last {0} days": "Últimos {0} días" };
    moqui.l10n = { localize: (text) => (text == null ? "" : catalog[text] !== undefined ? catalog[text] : text) };
    try {
        assert.equal(moqui.t("Open"), "Abrir");
        assert.equal(moqui.t("Close"), "Close", "not in the catalog");
        assert.equal(moqui.t("{count} members"), "{count} miembros", "no values: nothing filled");
        assert.equal(moqui.t("{count} members", { count: 3 }), "3 miembros");
        assert.equal(moqui.t("{by} added {user}", { by: "Ann", user: null }), "Ann added ", "a value it does not have is empty");
        assert.equal(moqui.t("Last {0} days", [7]), "Últimos 7 días", "{0} from an array");
        assert.equal(moqui.timeRangeName({ from: "now-7d" }), "Últimos 7 días");
    } finally {
        delete moqui.l10n;
    }
});
