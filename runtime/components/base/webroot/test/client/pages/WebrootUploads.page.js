/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
// moqui.uploads and m-upload-tracker (js/WebrootUploads.js) with a server of this page's own: it holds what arrived of each
// upload, and hold keeps its answers to parts until they are let go.
"use strict";
const uploads = moqui.uploads;
const PART = 100;
const server = { isGit: false, keepOut: null, rows: {}, calls: [], waiting: [], hold: false, down: false, refuse: null, busy: 0, most: 0 };
const params = (data) => (data instanceof FormData ? Object.fromEntries(data) : Object.assign({}, data));
const put = (row) => { row.status = "finished"; row.result = { driveId: "D", path: row.relativePath, name: row.fileName, outcome: "created" }; };
const answer = (name, sent) => {
    server.calls.push([name, sent.uploadId, sent.offset]);
    const row = server.rows[sent.uploadId];
    if (name === "uploadList") return { uploadList: Object.values(server.rows).filter((one) => one.status === "open" || one.status === "waiting") };
    if (name === "uploadGroupFinish") {
        const group = Object.values(server.rows).filter((one) => one.uploadGroupId === sent.uploadGroupId);
        group.filter((one) => one.status === "waiting").forEach((one) => {
            if (server.keepOut === one.fileName) { one.status = "open"; one.message = "You may not write there"; } else put(one);
        });
        return { status: "finished", isMore: false, itemList: group };
    }
    if (name === "start") {
        if (server.refuse) throw { status: 400, json: { errors: server.refuse } };
        server.rows[sent.uploadId] = row || { uploadId: sent.uploadId, fileName: sent.fileName, relativePath: sent.relativePath, uploadGroupId: sent.uploadGroupId, totalSize: Number(sent.totalSize), receivedSize: 0,
            modifiedDate: Number(sent.modifiedDate), status: "open", params: sent };
        return Object.assign({ found: true, partBytes: PART, minPartBytes: 10 }, server.rows[sent.uploadId]);
    }
    if (!row) return { found: false };
    if (name === "uploadCancel") { delete server.rows[sent.uploadId]; return {}; }
    if (name === "uploadPart") {
        const from = Number(sent.offset);
        if (from <= row.receivedSize) row.receivedSize = Math.max(row.receivedSize, from + sent.uploadPart.size);
    }
    if (name === "uploadFinish" || (name === "uploadPart" && row.receivedSize === row.totalSize)) {
        if (server.isGit && row.uploadGroupId) row.status = "waiting"; else put(row);
    }
    return Object.assign({ found: true, partBytes: PART, minPartBytes: 10 }, row);
};
moqui.request = async (url, options) => {
    if (server.down) throw { status: 0 };
    return { json: answer(url.split("/").pop(), params(options.params)) };
};
window.XMLHttpRequest = class {
    constructor() { this.upload = {}; }
    open(method, url) { this.url = url; }
    setRequestHeader() {}
    getResponseHeader() { return null; }
    abort() { if (!this.over) { this.over = true; server.busy--; this.onabort(); } }
    send(form) {
        server.most = Math.max(server.most, ++server.busy);
        const sent = params(form);
        const go = (lost) => {
            if (this.over) return;
            this.over = true;
            server.busy--;
            if (lost === "before") return this.onerror();
            const json = answer("uploadPart", sent);
            if (lost) return this.onerror();
            this.status = 200;
            this.responseText = JSON.stringify(json);
            this.onload();
        };
        this.upload.onprogress({ lengthComputable: true, loaded: sent.uploadPart.size / 2 });
        if (server.hold) server.waiting.push(go); else setTimeout(go, 1);
    }
};
const letGo = (lost) => server.waiting.splice(0).forEach((go) => go(lost));

const compiler = globalThis.VueCompilerDOM;
const host = document.createElement("div");
document.body.appendChild(host);
const app = Vue.createApp({ data() { return { userId: "BOB" }; }, template: '<m-upload-tracker :user-id="userId"></m-upload-tracker>' });
app.use(Quasar);
Object.keys(uploads.components).forEach((name) => app.component(name, uploads.components[name]));
app.mount(host);

const $ = (selector) => document.querySelector(selector);
const line = (name) => $('[data-upload="' + name + '"]');
const file = (name, size, time) => new File(["x".repeat(size)], name, { lastModified: time || 1700000000000 });
const until = async (check, what) => {
    for (let n = 0; n < 400; n++) { if (check()) return; await new Promise((resolve) => setTimeout(resolve, 10)); }
    assert.fail("waited for " + what);
};
const add = (files, more) => uploads.add(Object.assign({ url: "/apps/x/start", params: { driveId: "D", conflictPolicy: "replace" }, files }, more));
const asksToStay = () => { const event = new Event("beforeunload", { cancelable: true }); window.dispatchEvent(event); return event.defaultPrevented; };
const reset = async () => {
    uploads.stop();
    Object.assign(server, { isGit: false, keepOut: null, rows: {}, calls: [], waiting: [], hold: false, down: false, refuse: null, busy: 0, most: 0 });
    uploads.state.collapsed = false;
    localStorage.clear();
    await settled();
};

test("the component compiles", () => {
    const errors = [];
    compiler.compile(uploads.components["m-upload-tracker"].template, { mode: "function", onError: (err) => errors.push(err.message) });
    assert.deepEqual(errors, []);
    assert.equal($("[data-uploads]"), null, "nothing is shown without uploads");
});

test("files go in parts, three at once and each with one request at a time, and the answer says that all are there", async () => {
    server.hold = true;
    const there = [];
    const files = ["a", "b", "c", "d", "e"].map((name) => ({ file: file(name + ".txt", 250), relativePath: "folder/" + name + ".txt" }));
    const all = add(files, { onFile: (item) => there.push(item.result.path) });
    await until(() => server.waiting.length === 3, "three parts");
    await settled();
    assert.equal(document.querySelectorAll("[data-upload]").length, 5);
    assert.equal(line("a.txt").dataset.uploadState, "sending");
    assert.equal(line("e.txt").dataset.uploadState, "waiting");
    assert.match(line("a.txt").textContent, /50 B of 250 B/);
    assert.match($("[data-uploads-title]").textContent, /^Uploading 1 of 5 · \d+%$/);
    assert.equal(line("a.txt").querySelector("[role=progressbar]").getAttribute("aria-label"), "Uploads: a.txt");
    assert.equal($("[role=status]").textContent, "Uploading 5 files");
    assert.equal(asksToStay(), true);
    server.hold = false;
    letGo();
    const { isWhole, items } = await all;
    assert.equal(isWhole, true);
    assert.equal(items.length, 5);
    assert.equal(server.most, 3);
    assert.deepEqual(there.slice().sort(), files.map((one) => one.relativePath));
    const id = items[0].id;
    assert.deepEqual(server.calls.filter((call) => call[1] === id), [["start", id, undefined], ["uploadPart", id, "0"], ["uploadPart", id, "100"], ["uploadPart", id, "200"]]);
    assert.equal(server.rows[id].params.conflictPolicy, "replace");
    await settled();
    assert.equal(asksToStay(), false);
    assert.equal(localStorage.length, 0, "nothing is left to go on with");
    $("[data-uploads-close]").click();
    await settled();
    assert.equal($("[data-uploads]"), null);
    // the same file for the same target is the same upload, whatever is done with a name that is there
    const again = await add([files[0]], { params: { conflictPolicy: "skip", driveId: "D" } });
    assert.equal(again.items[0].id, id);
    const other = await add([files[0]], { params: { driveId: "E" } });
    assert.notEqual(other.items[0].id, id);
    await reset();
});

test("after a lost answer or connection it goes on where the server is, and a refusal waits for the person", async () => {
    server.hold = true;
    const all = add([file("film.mp4", 250)]);
    await until(() => server.waiting.length, "the first part");
    letGo("after");
    await until(() => line("film.mp4") && line("film.mp4").dataset.uploadState === "retrying", "the lost answer");
    assert.match(line("film.mp4").textContent, /It goes on by itself/);
    server.hold = false;
    window.dispatchEvent(new Event("online"));
    assert.equal((await all).isWhole, true);
    // the part whose answer was lost is sent again, in a smaller one
    const parts = server.calls.filter((call) => call[0] === "uploadPart").map((call) => Number(call[2]));
    assert.deepEqual(parts.slice(0, 2), [0, 0]);
    await reset();

    server.refuse = "The drive is full";
    const refused = await add([file("film.mp4", 250)]);
    assert.equal(refused.isWhole, false);
    await settled();
    assert.equal(line("film.mp4").dataset.uploadState, "failed");
    assert.match(line("film.mp4").textContent, /The drive is full/);
    assert.match($("[role=status]").textContent, /film.mp4 failed: The drive is full/);
    server.refuse = null;
    line("film.mp4").querySelector("[data-upload-retry]").click();
    await until(() => uploads.state.items[0].state === "done", "the second try");
    await reset();
});

test("one is paused, goes on and is cancelled by its buttons, which say its name, and the focus stays in the card", async () => {
    server.hold = true;
    const all = add([file("one.txt", 250), file("two.txt", 250)]);
    await until(() => server.waiting.length === 2, "two parts");
    await settled();
    const pause = line("one.txt").querySelector("[data-upload-pause]");
    assert.equal(pause.getAttribute("aria-label"), "Pause: one.txt");
    pause.focus();
    pause.click();
    await settled();
    assert.equal(line("one.txt").dataset.uploadState, "paused");
    assert.equal(server.busy, 1, "its request is ended");
    assert.equal(document.activeElement, $("[data-uploads-toggle]"));
    server.hold = false;
    letGo();
    line("one.txt").querySelector("[data-upload-resume]").click();
    await until(() => uploads.state.items.every((item) => item.state === "done"), "both");
    assert.equal((await all).isWhole, true);

    // paused while a part is read, before there is a request: none is sent, and the line stays as it is
    const parts = server.calls.length;
    const small = file("small.txt", 50);
    let read;
    small.slice = () => ({ arrayBuffer: () => new Promise((resolve) => { read = () => resolve(new ArrayBuffer(50)); }) });
    const held = add([small]);
    await until(() => read, "its bytes asked for");
    uploads.pause();
    read();
    await settled();
    assert.equal(uploads.state.items.find((item) => item.name === "small.txt").state, "paused");
    assert.deepEqual(server.calls.slice(parts).map((call) => call[0]), ["start"]);
    uploads.cancel();
    assert.equal((await held).isWhole, false);
    server.calls = [];

    server.hold = true;
    const third = add([file("three.txt", 250)]);
    await until(() => server.waiting.length, "its part");
    await settled();
    line("three.txt").querySelector("[data-upload-cancel]").click();
    assert.equal((await third).isWhole, false);
    await until(() => server.calls.some((call) => call[0] === "uploadCancel"), "the server is told");
    assert.equal(line("three.txt"), null);
    await reset();
});

test("after a reload it says what was interrupted, and goes on when the same file is chosen; a sign-out ends it", async () => {
    server.hold = true;
    add([file("film.mp4", 250), file("other.mp4", 250)]);
    await until(() => server.waiting.length === 2, "their parts");
    letGo();
    await until(() => server.waiting.length === 2, "the next ones");
    assert.equal(localStorage.length, 1);
    assert.ok(!JSON.stringify(localStorage).includes("film"), "the browser keeps no names");
    // as a page that is loaded again finds it
    server.waiting = [];
    server.hold = false;
    uploads.stop();
    server.calls = [];
    const seen = [];
    const off = uploads.watch((item) => seen.push(item.result.path));
    await uploads.restore();
    await settled();
    assert.equal($("[data-uploads-title]").textContent, "2 uploads were interrupted");
    assert.match(line("film.mp4").textContent, /Interrupted · 100 B of 250 B/);
    assert.equal(asksToStay(), false);
    assert.equal(uploads.choose([file("film.mp4", 251)]), 0, "a file of another size is not it");
    assert.equal(uploads.choose([file("film.mp4", 250)]), 1);
    await until(() => uploads.state.items.some((item) => item.name === "film.mp4" && item.state === "done"), "the rest of it");
    assert.deepEqual(seen, ["film.mp4"], "a page hears of it, though what added it is gone");
    off();
    assert.deepEqual(server.calls.filter((call) => call[0] === "uploadPart").map((call) => call[2]), ["100", "200"]);
    await settled();
    $("[data-uploads-discard]").click();
    await until(() => Object.values(server.rows).every((row) => row.status === "finished"), "the other is dropped");

    server.hold = true;
    const left = add([file("last.txt", 250)]);
    await until(() => server.waiting.length, "its part");
    for (const hook of moqui.beforeLogoutHooks || []) await hook();
    assert.equal((await left).isWhole, false);
    assert.equal(server.busy, 0);
    await settled();
    assert.equal($("[data-uploads]"), null);
    await reset();
});

test("on a drive kept in git the files of one add are saved together: not without one that is paused unless the person says so", async () => {
    server.isGit = true;
    server.hold = true;
    server.keepOut = "c.txt";
    const all = add(["a", "b", "c", "d"].map((name) => file(name + ".txt", 50)));
    await until(() => server.waiting.length === 3, "three parts");
    uploads.pause(uploads.state.items[0].id);
    uploads.cancel(uploads.state.items[3].id);
    server.hold = false;
    letGo();
    await until(() => uploads.state.items.filter((item) => item.state === "held").length === 2, "two that are whole");
    await settled();
    assert.equal(server.calls.some((call) => call[0] === "uploadGroupFinish"), false);
    assert.equal(asksToStay(), false, "they are on the server");
    assert.match($("[data-uploads-held]").textContent, /2 files are sent and not saved yet/);
    assert.match(line("b.txt").textContent, /Sent, not saved yet/);
    // a reload finds them the same, with the one to choose again
    uploads.stop();
    await all;
    await uploads.restore(true);
    await settled();
    assert.deepEqual(["a", "b", "c"].map((name) => line(name + ".txt").dataset.uploadState), ["needsFile", "held", "held"]);
    $("[data-uploads-save]").click();
    await until(() => uploads.state.items.find((item) => item.name === "b.txt").state === "done", "those that are here");
    await settled();
    assert.equal(server.calls.filter((call) => call[0] === "uploadGroupFinish").length, 1);
    assert.equal(line("c.txt").dataset.uploadState, "failed");
    assert.match(line("c.txt").textContent, /You may not write there/);
    // the other goes on, and with none left to wait for is saved by itself
    server.keepOut = null;
    line("c.txt").querySelector("[data-upload-cancel]").click();
    uploads.choose([file("a.txt", 50)]);
    await until(() => uploads.state.items.every((item) => item.state === "done"), "the last");
    assert.equal(server.calls.filter((call) => call[0] === "uploadGroupFinish").length, 2);
    await reset();
});

test("what is whole after a reload is saved when the person says so; what was not begun is said; closing the card gives up what failed", async () => {
    server.hold = true;
    add(["a", "b", "c", "d", "e"].map((name) => file(name + ".txt", 50)));
    await until(() => server.waiting.length === 3, "three parts");
    // a.txt is whole there, and its finish was never asked
    const first = server.rows[uploads.state.items[0].id];
    uploads.stop();
    first.receivedSize = 50;
    first.uploadGroupId = "";
    server.hold = false;
    server.calls = [];
    await uploads.restore();
    await settled();
    assert.equal(line("a.txt").dataset.uploadState, "held");
    assert.deepEqual(server.calls.map((call) => call[0]), ["uploadList"], "nothing is saved by itself");
    assert.match($("[data-uploads-not-begun]").textContent, /2 files were not begun/);
    $("[data-uploads-save]").click();
    await until(() => first.status === "finished", "a.txt saved");
    await reset();

    server.refuse = "The drive is full";
    const failed = await add([file("full.txt", 50)]);
    await settled();
    $("[data-uploads-close]").click();
    await until(() => server.calls.some((call) => call[0] === "uploadCancel" && call[1] === failed.items[0].id), "the server is told");
    assert.equal(localStorage.length, 0);
    await reset();
});

test("a cancel while the start is under way is sent once the start is answered", async () => {
    let answered;
    const request = moqui.request;
    moqui.request = (url, options) => url.endsWith("/start") ? new Promise((resolve) => { answered = () => resolve(request(url, options)); }) : request(url, options);
    const all = add([file("late.txt", 50)]);
    await until(() => answered, "the start");
    uploads.cancel();
    assert.equal((await all).isWhole, false);
    await settled();
    assert.deepEqual(server.calls, []);
    answered();
    await until(() => server.calls.length === 2, "both");
    assert.deepEqual(server.calls.map((call) => call[0]), ["start", "uploadCancel"]);
    assert.deepEqual(server.rows, {});
    moqui.request = request;
    await reset();
});
