/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
// The changes that wait in moqui.pageQueue, with a server made here.
"use strict";

const { pageQueue } = moqui;
const SCRIPTS = ["/libs/vue/vue.global.prod.js", "/js/MoquiLib.js", "/js/WebrootPageQueue.js"];
const quick = (queue) => Object.assign(queue.TIMES, { retryMs: [30, 60, 90, 120], askMs: 150, slowMs: 1000, turnMs: 2000, lookMs: 10, settleMs: 5 });
quick(pageQueue);
moqui.claimUnsent("BOB");
moqui.pageParameterNames.home = ["householdPartyId"];

const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const until = async (check, what) => {
    for (let n = 0; n < 600; n++) { if (await check()) return; await pause(5); }
    assert.fail("waited for " + what);
};
// The server: next has what happens to the posts that come, by their order: "lost" (done, its answer lost), "never" (it says nothing), "offline" (never came), a
// status, or an answer ({status, json, headers}, or {text, type, file} for one that is not JSON). What has a clientRef that it did is answered as before and not done again
const server = { posts: [], done: new Map(), next: [], waitMs: 0, now: 0, most: 0 };
const answer = (status, json, headers) => new Response(json === null ? "" : JSON.stringify(json), { status, headers: Object.assign({ "Content-Type": "application/json" }, headers) });
const serve = async (url, init) => {
    const body = Object.fromEntries(new URLSearchParams(init.body)), way = server.next.shift();
    server.posts.push(Object.assign({ path: url, household: new Headers(init.headers).get(moqui.PAGE_PARAMETERS), body }));
    server.most = Math.max(server.most, ++server.now);
    try {
        await pause(server.waitMs);
        if (way === "offline") throw new TypeError("no network");
        if (way === "never") return await new Promise((resolve, reject) => init.signal.addEventListener("abort", () => reject(Object.assign(new Error("stopped"), { name: "AbortError" }))));
        if (typeof way === "number") return way === 204 ? new Response(null, { status: way }) : answer(way, null);
        if (way && way.text !== undefined) return new Response(way.text, { status: 200, headers: Object.assign(way.type ? { "Content-Type": way.type } : {}, way.file ? { "Content-Disposition": way.file } : {}) });
        if (way && way !== "lost") return answer(way.status || 200, way.json, way.headers);
        if (!server.done.has(body.clientRef)) server.done.set(body.clientRef, body.what);
        if (way === "lost") throw new TypeError("broke off");
        return answer(200, { ok: true });
    } finally { server.now--; }
};
window.fetch = serve;
let isOnline = true;
Object.defineProperty(navigator, "onLine", { get: () => isOnline, configurable: true });
const online = (is) => { isOnline = is; window.dispatchEvent(new Event(is ? "online" : "offline")); };
const does = () => Array.from(server.done.values()).join();
const sent = () => server.posts.map(({ body }) => body.what).join();
const reset = () => { server.posts = []; server.done.clear(); server.next = []; server.waitMs = 0; server.most = 0; };
const make = (what, more) => pageQueue.send(Object.assign({ by: "chores", record: "Chore:1", key: "close", path: "/apps/home/Chores/done", params: { what }, words: "Bathroom: " + what }, more));
const says = (record) => pageQueue.waiting(record || "Chore:1").map((one) => one.values.what + " " + one.state);
const isQuiet = () => until(() => !pageQueue.state.items.length, "nothing to wait");
const kept = () => moqui.storageKeys(localStorage, "moqui.pageQueue.");

test("a change goes at once, with its key, its time and the household of the page it was made in", async () => {
    reset();
    moqui.pageParameters = { householdPartyId: "H1" };
    const before = Date.now(), told = [], off = pageQueue.watch("Chore:1", (list) => told.push(list.map((one) => one.state).join()));
    online(false);
    const { clientRef } = await make("Done", { params: { what: "Done", list: [{ a: 1 }], tag: ["x", "y"] } });
    assert.equal(kept().length + " " + moqui.unsentCount() + " " + localStorage.getItem(kept()[0]).includes("Bathroom"), "1 1 false");
    assert.deepEqual(says(), ["Done waiting"]);
    // another household's page by now
    moqui.pageParameters = { householdPartyId: "H2" };
    online(true);
    await isQuiet();
    const [{ path, household, body }] = server.posts;
    assert.deepEqual([path, household, body.clientRef, body.list, body.tag], ["/apps/home/Chores/done", "householdPartyId=H1", clientRef, '[{"a":1}]', "y"]);
    assert.ok(Number(body.pressedDate) >= before && Number(body.pressedDate) <= Date.now());
    assert.ok(told.includes("waiting") && told.includes("sending") && told[told.length - 1] === "", told.join("|"));
    assert.equal(kept().length + " " + server.posts.length, "0 1");
    off();
    moqui.pageParameters = {};
});

test("the changes of a record go in the order they were made; a second with the same key is added, takes the first's place, or is joined where the page can", async () => {
    reset();
    const off = pageQueue.register("lists", { join: (first, second) => (first.what.length + second.what.length > 3 ? null : { what: first.what + second.what }), words: ({ what }) => what.length + " changes" });
    online(false);
    await make("A");
    await make("B", { key: "note" });
    await make("C", { second: "replace" });
    await make("D");
    const list = (what) => make(what, { by: "lists", record: "List:1", key: "ops", second: "join" });
    for (const what of ["a", "b", "c", "d"]) await list(what);
    await make("n", { by: "lists", record: "List:1", key: "other" });
    // what was made in between keeps its place
    await list("e");
    assert.deepEqual(pageQueue.waiting("List:1").map((one) => one.values.what + ": " + one.words), ["abc: 3 changes", "d: Bathroom: d", "n: Bathroom: n", "e: Bathroom: e"]);
    // one that was never sent is taken back
    const { clientRef } = await make("E");
    assert.deepEqual([await pageQueue.take(clientRef), await pageQueue.take(clientRef)], [true, false]);
    online(true);
    await isQuiet();
    assert.equal(sent(), "B,C,D,abc,d,n,e");
    assert.equal(server.most, 1);
    off();
});

test("one that was sent once is never changed: its answer is lost, and the later one waits behind it with a key of its own", async () => {
    reset();
    server.next.push("lost", "lost");
    const first = await make("Done", { second: "replace" });
    await until(() => server.posts.length, "the first to go");
    const second = await make("Skip", { second: "replace" });
    assert.equal(await pageQueue.take(first.clientRef), false);
    await isQuiet();
    assert.equal(sent() + " " + does(), "Done,Done,Done,Skip Done,Skip");
    assert.deepEqual(Array.from(server.done.keys()), [first.clientRef, second.clientRef]);
    // the server that says nothing is not waited for without end
    server.next.push("never");
    await make("Late");
    await isQuiet();
    assert.equal(does(), "Done,Skip,Late");
});

test("tried again: no connection, 408, 425, 429 and 5xx. Trouble of one record holds up no other, and with no connection nothing else is asked", async () => {
    reset();
    server.next.push(408, 425, 429, 500, "offline", { status: 503, json: { errors: "busy" } });
    await make("Done");
    await isQuiet();
    assert.equal(server.posts.length + " " + does(), "7 Done");
    const { retryMs } = pageQueue.TIMES;
    for (const [way, order] of [[500, "one,two,one"], ["offline", "one,one,two"]]) {
        reset();
        pageQueue.TIMES.retryMs = [200];
        online(false);
        await make("one");
        await make("two", { record: "Chore:2" });
        server.next.push(way);
        online(true);
        await isQuiet();
        assert.equal(sent(), order);
    }
    pageQueue.TIMES.retryMs = retryMs;
});

test("a good status that is not of the transition is no answer: what the sign-in of a wifi says, or half an answer. Nothing, a text, a file and any JSON are answers", async () => {
    const { retryMs } = pageQueue.TIMES;
    pageQueue.TIMES.retryMs = [200];
    for (const way of [{ text: "<html>Sign in to the wifi</html>", type: "text/html" }, { text: "Welcome", type: "text/plain" }, { text: '{"ok":', type: "application/json" }]) {
        reset();
        server.next.push(way);
        await make("Done");
        await until(() => server.posts.length === 1 && says()[0] === "Done waiting", "it to wait");
        assert.deepEqual([moqui.unsentCount(), pageQueue.waiting("Chore:1")[0].isAnswered], [1, false]);
        await isQuiet();
        assert.equal(server.posts.length + " " + does(), "2 Done");
    }
    for (const way of [200, 204, { text: "" }, { text: "done", type: "text/plain;charset=UTF-8", file: "inline" }, { text: "a,b", type: "text/csv", file: 'attachment; filename="a.csv"' }, { text: "true", type: "application/json" },
        { json: { screenUrl: "/apps/home/Chores" } }]) {
        reset();
        server.next.push(way);
        await make("Done");
        await isQuiet();
        assert.equal(server.posts.length, 1, JSON.stringify(way));
    }
    pageQueue.TIMES.retryMs = retryMs;
});

test("a clock that is set back keeps nothing waiting", async () => {
    const { now } = Date, { setTimeout: later } = window, waits = [];
    try {
        for (const days of [1, 40]) {
            reset();
            Date.now = () => now() + days * 86400000;
            server.next.push("offline");
            const made = await make("Done");
            await until(() => says()[0] === "Done waiting", "the first try");
            Date.now = now;
            window.setTimeout = (fn, ms) => { waits.push(ms || 0); return later(fn, ms); };
            await pageQueue.start();
            await isQuiet();
            window.setTimeout = later;
            assert.deepEqual([server.posts.length, does(), server.posts[1].body.clientRef], [2, "Done", made.clientRef]);
        }
    } finally { Date.now = now; window.setTimeout = later; }
    assert.ok(Math.max(...waits) <= 2000, "no timer waits for the old clock: " + Math.max(...waits));
});

test("a storage that is full as a change is sent has no older state of it: the page has it, and asks before it is left", async () => {
    reset();
    online(false);
    await make("Done");
    assert.equal(kept().length + " " + pageQueue.unkept().length, "1 0");
    const { setItem } = Storage.prototype;
    Storage.prototype.setItem = function (name, value) { if (name.startsWith("moqui.pageQueue.")) throw new DOMException("full", "QuotaExceededError"); return setItem.call(this, name, value); };
    try {
        server.next.push("lost", "lost", "lost");
        server.waitMs = 20;
        online(true);
        await until(() => server.posts.length, "the first try");
        assert.deepEqual([kept().length, pageQueue.unkept().length, moqui.unsentCount()], [0, 1, 1]);
        const leaves = new Event("beforeunload", { cancelable: true });
        window.dispatchEvent(leaves);
        assert.equal(leaves.defaultPrevented, true);
        await isQuiet();
    } finally { Storage.prototype.setItem = setItem; }
    assert.equal(does() + " " + server.done.size, "Done 1");
});

test("what is done for another household is another change, not the same again nor in the first one's place", async () => {
    reset();
    online(false);
    for (const home of ["H1", "H2"]) await make(home, { second: "replace", parameters: { householdPartyId: home } });
    assert.deepEqual(says(), ["H1 waiting", "H2 waiting"]);
    await make("H2 again", { second: "replace", parameters: { householdPartyId: "H2" } });
    assert.deepEqual(says(), ["H1 waiting", "H2 again waiting"]);
    const formData = new FormData();
    formData.set("what", "pressed");
    for (const home of ["H1", "H2", "H2"]) {
        moqui.pageParameters = { householdPartyId: home };
        await pageQueue.press({ record: "Chore:2", by: "", second: "replace", label: "" }, { target: "/apps/home/Chores/done", formData });
    }
    moqui.pageParameters = {};
    assert.equal(says("Chore:2").length, 2);
    online(true);
    await isQuiet();
    assert.deepEqual(server.posts.filter(({ body }) => body.what === "pressed").map((one) => one.household), ["householdPartyId=H1", "householdPartyId=H2"]);
});

test("one that the server has trouble with for ever is given up, and what waited behind it goes", async () => {
    reset();
    const { retryMs } = pageQueue.TIMES;
    pageQueue.TIMES.retryMs = [150];
    server.next.push("offline", 500, 500, 500, 500, 500, 500, 500, 500);
    const { clientRef } = await make("bad");
    await make("good");
    await until(() => says()[0] === "bad waiting", "the first try");
    // it may only be the network
    await pageQueue.discard(clientRef);
    assert.deepEqual(says(), ["bad waiting", "good waiting"]);
    await until(() => server.posts.length === 3 && says()[0] === "bad waiting", "the server's trouble");
    assert.equal(await pageQueue.take(clientRef), false);
    server.next = [];
    await pageQueue.discard(clientRef);
    await isQuiet();
    assert.equal(does(), "good");
    pageQueue.TIMES.retryMs = retryMs;
});

test("one that is answered with another text for ever is given up, and what waited for it goes", async () => {
    reset();
    const { retryMs } = pageQueue.TIMES;
    pageQueue.TIMES.retryMs = [150];
    server.next = Array.from({ length: 20 }, () => ({ text: "<!DOCTYPE html><html>A screen</html>", type: "text/html" }));
    const { clientRef } = await make("bad");
    await make("good", { record: "Chore:2" });
    await until(() => server.posts.length === 2 && says()[0] === "bad waiting", "the second try");
    assert.equal(await pageQueue.take(clientRef), false);
    server.next = [];
    await pageQueue.discard(clientRef);
    assert.deepEqual(says(), []);
    await isQuiet();
    assert.equal(sent() + " " + does(), "bad,bad,good good");
    pageQueue.TIMES.retryMs = retryMs;
});

test("a page that does not know yet what the other app declares sends the household all the same", async () => {
    reset();
    const names = moqui.pageParameterNames.home;
    delete moqui.pageParameterNames.home;
    moqui.pageParameters = { householdPartyId: "H1" };
    const formData = new FormData();
    formData.set("what", "pressed");
    await make("sent");
    await pageQueue.press({ record: "Chore:2", by: "", second: "replace", label: "" }, { target: "/apps/home/Chores/done", formData });
    await isQuiet();
    assert.deepEqual(server.posts.map(({ household, body }) => body.what + " " + household), ["sent householdPartyId=H1", "pressed householdPartyId=H1"]);
    moqui.pageParameters = {};
    moqui.pageParameterNames.home = names;
});

test("Retry of one that was refused for want of a recent sign-in asks for it first, once, and does nothing when it is given up", async () => {
    reset();
    const asked = [];
    let answers = null;
    moqui.reauth = { ensure: () => { asked.push(server.posts.length); return new Promise((resolve, reject) => { answers = { resolve, reject }; }); } };
    server.next.push({ status: 400, json: { errors: "Sign in again to do this" }, headers: { "X-Moqui-Reauth": "required" } }, { status: 400, json: { errors: "The list is closed" } });
    const { clientRef } = await make("Done");
    await until(() => says()[0] === "Done refused", "the refusal");
    const first = pageQueue.retry(clientRef);
    await until(() => answers, "the question");
    assert.equal(await pageQueue.retry(clientRef), false);
    answers.reject({ reasonCode: "cancelled" });
    assert.deepEqual([await first, says(), server.posts.length], [false, ["Done refused"], 1]);
    const second = pageQueue.retry(clientRef);
    await pause(20);
    answers.resolve(true);
    assert.equal(await second, true);
    await until(() => (pageQueue.waiting("Chore:1")[0] || {}).error === "The list is closed", "the other refusal");
    // which is not for want of a sign-in
    await pageQueue.retry(clientRef);
    await isQuiet();
    assert.deepEqual([asked, sent(), does()], [[1, 1], "Done,Done,Done", "Done"]);
    delete moqui.reauth;
});

test("a 401 of before the person signed in again, which comes after it, holds nothing", async () => {
    reset();
    server.next.push(401);
    server.waitMs = 60;
    await make("Done");
    await until(() => server.posts.length, "the first try");
    await pageQueue.signedIn();
    await isQuiet();
    assert.equal(sent() + " " + does(), "Done,Done Done");
});

test("held until the person signed in again: 401, and a 403 without a reason", async () => {
    const asked = [];
    moqui.handleAjaxError = (err) => asked.push(err.status);
    for (const status of [401, 403]) {
        reset();
        server.next.push(status);
        await make("Done");
        await until(() => says()[0] === "Done held", "it to be held");
        await make("two", { record: "Chore:2" });
        await pause(150);
        assert.deepEqual([server.posts.length, says("Chore:2")[0]], [1, "two held"]);
        await pageQueue.signedIn();
        await isQuiet();
        assert.equal(sent(), "Done,Done,two");
    }
    delete moqui.handleAjaxError;
    assert.deepEqual(asked, [401]);
});

test("any other answer is a refusal: it stays with its words, holds up nothing behind it, and goes again as it was or is given up", async () => {
    for (const way of [{ status: 403, json: { errors: "Not yours" } }, { status: 400, json: { errors: ["Not", "yours"] } }, { json: { validationErrors: [{ field: "a", message: "Not yours" }] } }]) {
        reset();
        const refused = [], off = pageQueue.register("chores", { refused: (one) => { refused.push(one.error); return true; } });
        server.next.push(way);
        const { clientRef } = await make("Done");
        await until(() => says()[0] === "Done refused", "the refusal");
        await make("Skip", { second: "replace" });
        await until(() => does() === "Skip", "the one behind it");
        assert.deepEqual([pageQueue.waiting("Chore:1")[0].error, refused, moqui.unsentCount()], ["Not yours", ["Not yours"], 1]);
        await pageQueue.retry(clientRef);
        await isQuiet();
        assert.equal(does(), "Skip,Done");
        assert.equal(server.posts[2].body.clientRef, clientRef);
        server.next.push(way);
        const other = await make("Again");
        await until(() => says()[0] === "Again refused", "the other refusal");
        await pageQueue.discard(other.clientRef);
        assert.equal(moqui.unsentCount() + " " + does(), "0 Skip,Done");
        off();
    }
});

test("an answer that refuses parts: each stays as a refusal with the values of the whole, is told where no page shows it, and the whole goes again", async () => {
    reset();
    const told = [], answered = [];
    moqui.notifyMessages = (messages) => told.push(messages[0]);
    const off = pageQueue.register("chores", { answered: (one, json) => { answered.push(json.refusedList ? json.refusedList.length : 0); return true; } });
    server.next.push({ json: { refusedList: [{ clientRef: "p1", words: "The list is closed" }, { clientRef: "p2", words: "No such line" }] } });
    const { clientRef } = await make("ops", { words: "3 changes", link: "/qapps/home/Shop" });
    await until(() => told.length, "the notice");
    assert.deepEqual(told, [{ type: "warning", message: "Not sent: 3 changes. The list is closed No such line", link: "/qapps/home/Shop", linkText: "Open" }]);
    assert.deepEqual(pageQueue.waiting("Chore:1").map((one) => [one.part, one.error, one.values.what, one.clientRef === clientRef]), [["p1", "The list is closed", "ops", true], ["p2", "No such line", "ops", true]]);
    await pageQueue.discard(clientRef, "p1");
    const end = pageQueue.watch("Chore:1");
    server.next.push({ json: { refusedList: [{ clientRef: "p1", words: "Closed" }, { clientRef: "p2", words: "Still not" }] } });
    await pageQueue.retry(clientRef);
    await until(() => (pageQueue.waiting("Chore:1")[0] || {}).error === "Still not", "the second refusal");
    // the one that was given up is not to be done now
    assert.equal(server.posts[1].body.discardedRefs, '["p1"]');
    assert.equal(server.posts[1].body.clientRef + " " + told.length + " " + pageQueue.waiting("Chore:1").length, clientRef + " 1 1");
    await pageQueue.retry(clientRef);
    await isQuiet();
    assert.deepEqual(answered, [2, 2, 0]);
    end();
    off();
    delete moqui.notifyMessages;
});

test("at most 200 wait, of 64 KB each: one more is refused at its row, in the page alone", async () => {
    reset();
    online(false);
    const large = await make("x".repeat(66000));
    assert.ok(large.refused && pageQueue.waiting("Chore:1")[0].state === "refused");
    await pageQueue.discard(large.clientRef);
    await Promise.all(Array.from({ length: 200 }, (none, at) => make("n" + at, { record: "Many:" + at })));
    const more = await make("more");
    assert.deepEqual([kept().length, !!more.refused, says()[0], pageQueue.unkept().length, moqui.unsentCount()], [200, true, "more refused", 1, 201]);
    const leaves = new Event("beforeunload", { cancelable: true });
    window.dispatchEvent(leaves);
    assert.equal(leaves.defaultPrevented, true);
    // there is room again
    await pageQueue.take(pageQueue.waiting("Many:7")[0].clientRef);
    assert.equal(await pageQueue.retry(more.clientRef), true);
    assert.equal(says()[0] + " " + kept().length, "more waiting 200");
    kept().forEach((name) => localStorage.removeItem(name));
    await pageQueue.start();
    online(true);
    await isQuiet();
});

test("what an act of Assist's presses leaves nothing here", async () => {
    moqui.actLoad = {};
    try { assert.ok((await make("Done")).refused); } finally { moqui.actLoad = null; }
    assert.equal(pageQueue.state.items.length + kept().length, 0);
});

// another tab of this browser, of userId
const tab = async (userId, more) => {
    const other = await harness.frame(SCRIPTS, Object.assign({ fetch: serve }, more));
    quick(other.moqui.pageQueue);
    other.moqui.claimUnsent(userId);
    return other;
};

for (const isLocked of [true, false]) test("two tabs: one at a time sends, each change once, and the other's page is told (" + (isLocked ? "the browser's locks" : "no locks") + ")", async () => {
    reset();
    const locks = pageQueue.locks, other = await tab("BOB"), queue = other.moqui.pageQueue, heard = [];
    if (isLocked) assert.ok(locks(), "this browser has locks"); else pageQueue.locks = queue.locks = () => null;
    queue.register("chores", { answered: (one, json) => { heard.push(json); return true; } });
    server.waitMs = 10;
    const there = (what) => queue.send({ by: "chores", record: "Chore:" + what, key: "close", path: "/apps/home/Chores/done", params: { what } });
    await Promise.all([make("1", { record: "Chore:a" }), there("2"), make("3", { record: "Chore:b" }), there("4"), make("5", { record: "Chore:c" })]);
    await until(() => server.done.size === 5 && !kept().length && !queue.state.items.length && !pageQueue.state.items.length, "all to be sent");
    assert.equal(server.posts.length + " " + server.most, "5 1");
    // each answer of its own tab, or only that there was one
    await until(() => heard.length === 5, "the other tab to hear of all");
    pageQueue.locks = locks;
    other.moqui.pageQueue.stop();
});

test("over a reload it waits for the same person, and goes; a sign-out and another account's sign-in remove it", async () => {
    reset();
    online(false);
    await make("Done");
    await make("Skip");
    // the page of before is gone: a tab without a connection of its own
    const next = await tab("BOB");
    Object.defineProperty(next.navigator, "onLine", { get: () => isOnline, configurable: true });
    await next.moqui.pageQueue.start();
    assert.deepEqual(next.moqui.pageQueue.waiting("Chore:1").map((one) => one.values.what), ["Done", "Skip"]);
    isOnline = true;
    await next.moqui.pageQueue.start(true);
    await until(() => !kept().length, "both to go");
    assert.equal(sent(), "Done,Skip");
    await until(() => !pageQueue.state.items.length, "the first page to see it");
    online(false);
    await make("Bob's");
    assert.equal(moqui.unsentCount(), 1);
    next.moqui.claimUnsent("ANN");
    assert.equal(kept().length, 0);
    await pageQueue.start(true);
    online(true);
    assert.equal(pageQueue.state.items.length + " " + !!(await make("late")).refused + " " + server.posts.length, "0 true 2");
    // and a sign-out
    moqui.claimUnsent("BOB");
    online(false);
    await make("Bob's");
    assert.equal(moqui.unsentCount() + " " + kept().length, "1 1");
    await moqui.forgetUnsent();
    await pageQueue.start();
    assert.equal(moqui.unsentCount() + " " + kept().length + " " + pageQueue.state.items.length, "0 0 0");
    online(true);
    moqui.claimUnsent("BOB");
    next.moqui.pageQueue.stop();
});

test("in the desktop and phone apps it is in the page alone, which asks before it is left, and a sign-out counts it", async () => {
    reset();
    const app = await tab(null, { moquiDesktop: { outbox: { add() {} }, storageScope: "acct1" } }), queue = app.moqui.pageQueue;
    server.next.push("offline");
    await queue.send({ record: "Chore:1", key: "close", path: "/apps/home/Chores/done", params: { what: "Done" } });
    await until(() => server.posts.length, "the first try");
    assert.deepEqual([app.moqui.unsentCount(), Object.keys(localStorage).filter((name) => name.includes("pageQueue")).length], [1, 0]);
    const leaves = new app.Event("beforeunload", { cancelable: true });
    app.dispatchEvent(leaves);
    assert.equal(leaves.defaultPrevented, true);
    await until(() => does() === "Done" && !app.moqui.unsentCount(), "it to go");
    queue.stop();
});
