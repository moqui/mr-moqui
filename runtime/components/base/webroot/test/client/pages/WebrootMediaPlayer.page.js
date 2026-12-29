/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
// The player (js/WebrootMediaPlayer.js) with sounds made here. The first play loads its file, as in the shell.
"use strict";
const media = moqui.media, state = media.state;
Quasar.QDialog.props.transitionDuration.default = 0;

const $ = (selector) => document.querySelector(selector);
const until = async (check, what) => {
    for (let n = 0; n < 1000; n++) { const value = check(); if (value) return value; await new Promise((resolve) => setTimeout(resolve, 5)); }
    assert.fail("waited for " + what + ": " + JSON.stringify([state.index, state.status, state.message, state.position]));
};
// a quiet tone of some seconds, as a WAV of 8 bits
const RATE = 8000;
const tone = (seconds) => {
    const count = Math.round(seconds * RATE), bytes = new Uint8Array(44 + count), view = new DataView(bytes.buffer);
    const text = (at, letters) => Array.from(letters).forEach((letter, n) => { bytes[at + n] = letter.charCodeAt(0); });
    text(0, "RIFF"); view.setUint32(4, 36 + count, true); text(8, "WAVEfmt "); view.setUint32(16, 16, true); view.setUint16(20, 1, true); view.setUint16(22, 1, true);
    view.setUint32(24, RATE, true); view.setUint32(28, RATE, true); view.setUint16(32, 1, true); view.setUint16(34, 8, true); text(36, "data"); view.setUint32(40, count, true);
    for (let i = 0; i < count; i++) bytes[44 + i] = 128 + 8 * Math.sin(i / 3);
    return URL.createObjectURL(new Blob([bytes], { type: "audio/wav" }));
};
const short = tone(0.9), long = tone(60);
const tracks = (count, source) => Array.from({ length: count }, (none, n) => ({ id: "t" + n, title: "Track " + n, line: "Carol Jones", source: source || (() => long) }));
const ids = () => state.items.map((entry) => entry.id).join(" ");
const audios = () => Array.from(document.querySelectorAll("#m-media-elements audio"));

let told = [];
media.watch((event) => told.push(event));
const app = Vue.createApp({ data: () => ({ state }), template: '<q-layout view="hHh LpR fFf"><q-page-container><q-page></q-page></q-page-container><m-media-bar v-if="state.on"></m-media-bar></q-layout>' });
app.use(Quasar);
["m-media-bar", "m-media-queue"].forEach((name) => app.component(name, moqui.qvt.components[name]));
const host = document.createElement("div");
document.body.appendChild(host);
media.bindAccount("BOB");
app.mount(host);

const fresh = async () => {
    await media.ready();
    media.clear();
    Object.assign(media.TIMES, { retryMs: 20, skipMs: 20, prepareMs: 60000, ahead: 20, sleepBack: 30 });
    media.setRepeat("off");
    media.setSpeed(1);
    told = [];
};

test("one track follows the other, which was loaded ahead, and a page is told of each", async () => {
    assert.deepEqual(Object.keys(state), ["on"]);
    await media.play({ items: tracks(2, () => short) });
    assert.equal(state.on, true);
    await until(() => state.position > 0.6, "the first track");
    assert.ok(audios().every((el) => el.hasAttribute("src")), "the second is loaded while the first plays");
    await until(() => state.status === "ended", "the end");
    assert.deepEqual(told.map((event) => event.type + " " + event.item.id), ["start t0", "end t0", "start t1", "end t1"]);
    assert.equal(state.isPlaying, false);
});

test("the queue: next, order, mixed and back, taken out, and previous within three seconds", async () => {
    await fresh();
    media.play({ items: tracks(4), start: "t1" });
    media.add({ id: "next", source: () => long }, { next: true });
    media.add({ id: "last", source: () => long });
    assert.equal(ids(), "t0 t1 next t2 t3 last");
    media.move(5, 0);
    assert.equal(ids() + " " + state.index, "last t0 t1 next t2 t3 2");
    media.shuffle(true);
    assert.equal(state.items[0].id + " " + state.index, "t1 0");
    media.add({ id: "more", source: () => long }, { next: true });
    media.shuffle(false);
    assert.equal(ids() + " " + state.index, "last t0 t1 more next t2 t3 2");
    media.remove(2);
    assert.equal(state.current.id + " " + state.isPlaying, "more true");
    await until(() => audios().some((el) => !el.paused), "it to play");
    media.seek(10);
    media.previous();
    assert.equal(state.current.id + " " + state.position, "more 0");
    media.previous();
    assert.equal(state.current.id, "t0");
    media.setRepeat("all");
    media.jump(5);
    media.next();
    assert.equal(state.current.id, "last");
});

test("what is gone is skipped with a word, and three in a row end it", async () => {
    await fresh();
    harness.allowProblems();
    const gone = () => { throw { status: 404, message: "Not available" }; };
    media.play({ items: [{ id: "gone", title: "Gone", source: gone }].concat(tracks(1)) });
    await until(() => state.message, "the word");
    assert.equal(state.message, "Gone is skipped. Not available");
    await until(() => state.position > 0, "the next one");
    assert.equal(state.items[0].problem, "Not available");
    media.play({ items: tracks(9, gone) });
    await until(() => !state.isPlaying, "the end of it");
    assert.equal(state.index + " " + state.status, "2 failed");
    // a part of a book is never left out by itself
    media.play({ items: tracks(2, gone).map((one) => Object.assign(one, { kind: "book" })) });
    await until(() => !state.isPlaying, "the book to stop");
    assert.equal(state.index, 0);
});

test("it waits for the connection, the sign-in and a copy that is being made, and goes on by itself where it was", async () => {
    await fresh();
    let answer = null;
    const seen = new Set();
    media.play({ items: [{ id: "a", source: () => { if (answer) throw answer; return long; } }] });
    await until(() => state.position > 0, "it to play");
    for (const [status, word] of [[0, "waiting"], [401, "signin"], [503, "preparing"]]) {
        media.pause();
        answer = { status };
        audios().forEach((el) => { el.removeAttribute("src"); el.load(); });
        media.seek(20);
        media.resume();
        await until(() => state.status === word, word);
        seen.add(state.message);
        answer = null;
        await until(() => state.position > 20, "it to go on after " + word);
        assert.ok(state.position < 22, "at its place");
    }
    assert.equal(seen.size, 3);
    assert.equal(state.message, "");
});

test("the sleep timer: at the end of the chapter, and after minutes with the last of a book to be heard again", async () => {
    await fresh();
    const book = () => media.play({ items: [{ id: "b", kind: "book", chapters: [{ title: "One", start: 0 }, { title: "Two", start: 40 }], source: () => long }], position: 39.6 });
    book();
    media.setSleep({ at: "chapter" });
    await until(() => state.message, "the end of the chapter");
    assert.equal(state.position + " " + state.isPlaying + " " + state.chapter, "40 false 1");
    media.resume();
    media.setSleep({ minutes: 0.005 });
    await until(() => !state.isPlaying, "the time to be over");
    assert.ok(state.position > 9 && state.position < 11, "30 seconds back: " + state.position);
    assert.equal(audios()[0].volume, 1);
});

test("the bar is the foot of the page, says what plays, and its queue is moved by keys", async () => {
    await fresh();
    media.play({ items: tracks(3) });
    const bar = await until(() => $("[data-media-bar]"), "the bar");
    await until(() => moqui.footHeight > 40, "the room for it");
    assert.equal(bar.getAttribute("role") + " " + bar.getAttribute("aria-label"), "region Player");
    assert.equal($("[data-media-name]").textContent, "Track 0Carol Jones");
    assert.equal($("[data-media-play]").getAttribute("aria-label"), "Pause");
    $("[data-media-play]").click();
    await settled();
    assert.equal(state.isPlaying + " " + $("[data-media-play]").getAttribute("aria-label"), "false Play");
    $("[data-media-queue]").click();
    const first = await until(() => $("[data-media-row='0'] .m-media-row-name"), "the queue");
    first.focus();
    first.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", altKey: true, bubbles: true, cancelable: true }));
    await settled();
    assert.equal(ids() + " " + state.index, "t1 t0 t2 1");
    assert.equal(document.activeElement.textContent, "Track 0Carol Jones");
    media.clear();
    await until(() => !$("[data-media-bar]"), "the bar to go");
    assert.equal(moqui.footHeight, 0);
});

test("kept over a reload are ids, titles and the place, for this account alone, and nothing after a sign-out", async () => {
    await fresh();
    const request = moqui.request;
    moqui.request = async (url, { params }) => ({ json: { url: long, line: "Of " + params.id } });
    try {
        media.play({ items: tracks(3), start: 1, source: "/apps/x/source" });
        media.clear();
        const kept = () => JSON.parse(localStorage.getItem("moqui.media.BOB"));
        media.play({ items: tracks(3).map(({ id, title, line }) => ({ id, title, line })), start: 1, source: "/apps/x/source" });
        await until(() => state.position > 0 && kept(), "it to be kept");
        media.seek(30);
        media.pause();
        assert.deepEqual(kept().items[1], { id: "t1", kind: "music", title: "Track 1", length: 0, source: "/apps/x/source", page: "" });
        assert.equal(localStorage.getItem("moqui.media.BOB.place"), '{"id":"t1","index":1,"position":30}');
        // as a page that loads: nothing is here yet
        const stored = ["", ".place"].map((name) => ["moqui.media.BOB" + name, localStorage.getItem("moqui.media.BOB" + name)]);
        media.clear();
        assert.equal(kept(), null);
        stored.forEach(([key, value]) => localStorage.setItem(key, value));
        await media.restore();
        assert.equal([state.current.id, state.current.line, state.position, state.isPlaying].join(" "), "t1 Of t1 30 false");
        media.bindAccount("CAROL");
        assert.equal(kept(), null);
        localStorage.setItem("moqui.media.CAROL", "{}");
        moqui.beforeLogoutHooks.forEach((hook) => hook());
        assert.equal(state.on + " " + Object.keys(localStorage).filter((key) => key.startsWith("moqui.media.")).length, "false 0");
    } finally { moqui.request = request; }
});
