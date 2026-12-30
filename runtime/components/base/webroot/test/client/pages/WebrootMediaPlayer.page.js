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
moqui.claimUnsent("BOB");
media.bindAccount("BOB");
app.mount(host);

const fresh = async () => {
    await media.ready();
    media.clear();
    Object.assign(media.TIMES, { retryMs: 20, skipMs: 20, prepareMs: 60000, ahead: 20, sleepBack: 30 });
    media.setRepeat("off");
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

test("of the versions of a film the one plays that this browser can, and one that it cannot is made for it", async () => {
    await fresh();
    const sound = { codec: "opus", channels: 2 }, picture = (codec, height) => ({ codec, width: height * 16 / 9, height, frameRate: 25 });
    const files = [{ name: "2160p", url: long + "#a", copyUrl: long + "#a", video: picture("none.1", 2160), sound }, { name: "1080p", url: long + "#b", copyUrl: long + "#b", video: picture("vp09.00.10.08", 1080), sound }];
    await media.play({ items: [{ id: "film", kind: "video", title: "Film", source: () => ({ files, about: { id: "film" } }) }] });
    await until(() => state.isPlaying && state.position > 0, "the film");
    assert.deepEqual(JSON.parse(JSON.stringify([state.version, state.versions, state.about])), [{ index: 1, isCopy: false }, [{ name: "2160p", height: 2160 }, { name: "1080p", height: 1080 }], { id: "film" }]);
    media.seek(20);
    media.setVersion(0);
    await until(() => state.version && state.version.index === 0 && state.position >= 20 && !state.status, "the other version");
    assert.equal(state.version.isCopy, true);
    // the sound of the file plays here, so the copy keeps it
    assert.ok(media.videoElement().src.endsWith("#a&keeps=audio"), media.videoElement().src);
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

test("of a file that this browser does not play the source is asked once for a copy", async () => {
    await fresh();
    harness.allowProblems();
    const bad = () => URL.createObjectURL(new Blob(["no sound"], { type: "audio/x-ms-wma" }));
    const first = bad(), asked = [];
    const from = (copy) => ({ id, isUnplayed }) => { asked.push(id + " " + !!isUnplayed); return isUnplayed ? copy : first; };
    media.play({ items: [{ id: "now", source: from(short) }, { id: "ahead", source: from(short) }] });
    await until(() => state.status === "ended", "both copies to have played");
    assert.deepEqual(asked, ["now false", "now true", "ahead false", "ahead true"]);
    // the same address, and a copy that does not play either
    for (const copy of [first, bad()]) {
        media.play({ items: [{ id: "none", source: from(copy) }] });
        await until(() => state.status === "failed", "it to be given up");
        assert.equal(state.items[0].problem, "This browser does not play it");
    }
    assert.equal(asked.length, 8);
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
    media.sleepAgain();
    assert.equal([state.isPlaying, state.sleep.minutes, state.slept].join(" "), "true 0.005 ");
    // a phone that is turned in the last minute has five more, and so has a headset's button
    await until(() => { [[0, 9.8], [9.8, 0]].forEach(([x, y]) => window.dispatchEvent(new DeviceMotionEvent("devicemotion", { accelerationIncludingGravity: { x, y, z: 0 } }))); return media.sleepLeft() > 290; }, "more time");
    assert.equal(state.isPlaying, true);
});

test("chapters go over the parts of a book, whose lengths are known before they are loaded, and so do its timer and its bookmarks", async () => {
    await fresh();
    const request = moqui.request, sent = [];
    let refusal = null;
    moqui.request = async (url, { params }) => { if (refusal) throw refusal; sent.push(Object.assign({ url }, params)); return { json: {} }; };
    try {
        const chapters = [[{ title: "One", start: 0 }, { title: "Two", start: 50 }], [], [{ title: "Three", start: 10 }]];
        const parts = chapters.map((list, index) => ({ id: "c" + index, kind: "book", title: "File " + index, length: 60, chapters: list, group: { id: "sea", title: "The sea", index, count: 3 }, source: () => long, bookmark: "/apps/x/bookmark" }));
        media.play({ items: parts });
        assert.deepEqual([state.wholeLength, state.chapters.map((one) => one.title + " " + one.start)], [180, ["One 0", "Two 50", "Three 130"]]);
        media.next();
        media.setSpeed(2);
        media.setSleep({ at: "chapter" });
        await until(() => state.position > 50, "the second chapter");
        const left = [media.sleepLeft(), media.timeLeft().chapter, media.timeLeft().whole];
        assert.ok(left[0] > 38 && left[0] <= 40 && left[1] > 38 && left[1] <= 40 && left[2] > 63 && left[2] <= 65, String(left));
        media.seek(119.6);
        await until(() => state.current.id === "c2" && state.isPlaying, "the chapter to go on in the third part");
        assert.equal(state.chapter, 1);
        media.seek(129.7);
        await until(() => state.message, "its end");
        assert.deepEqual([state.current.id, state.position, state.chapter, state.isPlaying], ["c2", 10, 2, false]);
        media.previous();
        assert.deepEqual([state.current.id, state.position], ["c0", 50]);
        media.toChapter(2);
        media.skip(-20);
        assert.deepEqual([state.current.id, state.position], ["c1", 50]);
        assert.equal(media.bookmark(), true);
        const { url, id, position, chapter, clientRef } = await until(() => sent[0], "the bookmark");
        assert.deepEqual([url, id, position, chapter, !!clientRef, state.message], ["/apps/x/bookmark", "c1", 50, "Two", true, "Bookmark at 1:50"]);
        refusal = { status: 404 };
        media.bookmark();
        await until(() => state.message === "The bookmark could not be kept", "the refusal");
        $("[data-media-chapters-button]").click();
        (await until(() => $("[data-media-chapter='0']"), "the chapters")).click();
        await until(() => !$("[data-media-chapter]"), "the list to close");
        assert.deepEqual([state.current.id, state.position < 1], ["c0", true]);
    } finally { media.clear(); moqui.request = request; }
});

test("music is set aside for a book or a film, and is there again as it was, paused", async () => {
    await fresh();
    media.play({ items: tracks(3), start: 1, repeat: "all" });
    media.shuffle(true);
    const mixed = ids();
    await until(() => state.position > 0, "the music");
    media.seek(20);
    const book = (id, url) => ({ items: [{ id, kind: "book", source: () => url }] });
    media.play(book("b1", long));
    assert.deepEqual([state.aside, state.repeat, state.isShuffled, ids()], ["music", "off", false, "b1"]);
    // songs that are added meanwhile are for the music
    media.add({ id: "more", source: () => long });
    media.play(book("b2", tone(0.3)));
    await until(() => state.current.kind === "music", "the end of the second book");
    assert.deepEqual([ids(), state.current.id, Math.floor(state.position), state.isPlaying, state.repeat, state.isShuffled, state.aside], [mixed + " more", "t1", 20, false, "all", true, ""]);
    media.shuffle(false);
    assert.equal(ids(), "t0 t1 t2 more");
    // one queue at the most is aside: that which played just before
    media.play(book("b3", long));
    media.seek(30);
    media.play({ items: [{ id: "film", kind: "video", source: () => long }] });
    assert.equal(state.aside, "book");
    media.clear();
    assert.deepEqual([state.current.id, state.position, state.isPlaying, state.aside], ["b3", 30, false, ""]);
    media.play({ items: tracks(1) });
    assert.equal(state.aside, "");
    media.clear();
    assert.equal(state.on, false);
});

test("a book goes on where it was, or where its source says, and an explicit start is the start", async () => {
    await fresh();
    let answer = null;
    const start = () => ({ url: long, start: 20, speed: 1.5 });
    media.play({ items: [{ id: "a", kind: "book", source: start }, { id: "b", kind: "book", source: () => new Promise((resolve) => { answer = resolve; }) }, { id: "m", source: () => long }] });
    await until(() => state.position > 20, "the place of its source");
    assert.equal(state.speed, 1.5);
    media.seek(33);
    media.jump(1);
    await until(() => answer, "the second to be asked");
    media.seek(7);
    answer(start());
    await until(() => state.position > 7, "the second");
    assert.ok(state.position < 9, "the seek made while it was asked holds: " + state.position);
    media.jump(0);
    await until(() => state.position > 33, "the first again");
    assert.ok(state.position < 35, "where it was");
    // its own row, while it plays and paused
    media.jump(0);
    media.pause();
    media.jump(0);
    assert.ok(state.isPlaying && state.position > 33, "it goes on: " + state.position);
    media.setSleep({ at: "track" });
    media.seek(59.8);
    await until(() => !state.isPlaying, "the end of it");
    assert.equal([state.current.id, state.status, state.message].join("|"), "b||The sleep timer stopped it");
    media.jump(2);
    assert.equal(state.speed, 1);
    media.play({ items: [{ id: "a", kind: "book", source: start }], position: 0 });
    await until(() => state.position > 0, "the start");
    assert.ok(state.position < 5);
});

test("it is still during a call, also when its element is played by itself", async () => {
    await fresh();
    media.play({ items: tracks(1) });
    await until(() => state.position > 0, "it to play");
    const call = moqui.sound.claim({ kind: "call", pause: () => {}, resume: () => {} });
    try {
        assert.equal(state.isPlaying, false);
        const el = audios().find((one) => one.hasAttribute("src"));
        await el.play().catch(() => {});
        await until(() => el.paused, "it to be still");
        assert.equal(state.isPlaying + " " + state.message, "false This does not play during a call");
    } finally { call.release(false); }
});

test("the parts of a book are one, and its progress goes to its path", async () => {
    await fresh();
    const request = moqui.request, sent = [], page = moqui.pageParameters;
    let answer = { revision: 5 };
    moqui.pageParameterNames.x = ["householdPartyId"];
    moqui.pageParameters = { householdPartyId: "JONES_HH" };
    moqui.request = async (url, { params, pageParameters }) => {
        if (url === "/apps/x/source") return { json: { url: long, revision: 4 } };
        sent.push(Object.assign({ url, pageParameters }, params));
        return { json: answer };
    };
    try {
        const part = (index) => ({ id: "p" + index, kind: "book", title: "Part " + (index + 1), length: 60, group: { id: "book", title: "The sea", index, count: 3, offset: index * 60, length: 180 } });
        media.play({ items: [0, 1, 2].map(part).concat({ id: "m" }), source: "/apps/x/source", progress: "/apps/x/progress" });
        await until(() => sent.length, "the start");
        assert.deepEqual([sent[0].url, sent[0].event, sent[0].id, sent[0].groupId, sent[0].revision, sent[0].pageParameters.householdPartyId], ["/apps/x/progress", "start", "p0", "book", 4, "JONES_HH"]);
        media.seek(130);
        assert.deepEqual([state.current.id, state.position, state.wholePosition, state.wholeLength], ["p2", 10, 130, 180]);
        media.skip(-30);
        assert.equal(state.current.id + " " + state.position, "p1 40");
        const seek = await until(() => sent.find((one) => one.event === "seek" && one.id === "p1"), "the place");
        assert.deepEqual([seek.position, seek.moved, seek.revision, seek.device, seek.fraction], [40, true, 5, moqui.mediaProgress.deviceKey(), 100 / 180]);
        assert.ok(sent.every((one, n) => !n || one.at > sent[n - 1].at), "each later than the one before");
        media.setSpeed(2);
        assert.ok(state.items.slice(0, 3).every((entry) => entry.speed === 2));
        media.move(3, 0);
        assert.equal(ids(), "m p0 p1 p2");
        await until(() => state.position > 40, "the second part to play");
        // another device was at another place since
        answer = { conflict: { id: "p0", position: 12, text: "On your phone you were in part 1" }, revision: 9 };
        media.pause();
        const there = await until(() => $("[data-media-go-there]"), "the question");
        assert.ok($("[data-media-conflict]").textContent.startsWith("On your phone you were in part 1"));
        answer = { revision: 10 };
        there.click();
        assert.equal(state.current.id + " " + state.position, "p0 12");
        await until(() => sent.some((one) => one.revision === 9), "the place that was chosen");
        $("[data-media-queue]").click();
        await until(() => document.querySelectorAll("[data-media-part]").length === 3, "the parts");
        assert.equal(document.querySelectorAll("[data-media-row]").length, 2);
        $("[data-media-row='1'] [data-media-parts]").click();
        await until(() => !$("[data-media-part]"), "the parts to be folded");
        media.jump(2);
        media.remove(2);
        assert.equal(state.items.length + " " + state.current.id, "1 m");
        // parts of which no length is known: a file is left only past its own end
        media.play({ items: [0, 1, 2].map((index) => ({ id: "u" + index, kind: "book", group: { id: "unknown", index } })), source: "/apps/x/source" });
        await until(() => state.position > 0, "the first part");
        media.seek(45);
        assert.equal(state.current.id + " " + state.position, "u0 45");
        media.skip(30);
        assert.deepEqual([state.current.id, state.position, state.wholePosition], ["u1", 15, 75]);
    } finally { media.clear(); moqui.request = request; moqui.pageParameters = page; }
});

test("a place that was not sent is kept for the account, one of each thing, sent in order when it can be, and gone with a sign-out", async () => {
    await fresh();
    const places = moqui.mediaProgress, request = moqui.request, sent = [], key = places.deviceKey(), wait = places.TIMES.retryMs;
    const kept = () => moqui.storageKeys(localStorage, "moqui.mediaProgress.BOB/tab.");
    let isGone = true, conflict = null;
    moqui.request = async (path, { params }) => { if (isGone) throw { status: 0 }; sent.push(params); return { json: { revision: 7, conflict } }; };
    const send = (key, at, more) => places.send(Object.assign({ key, path: "/apps/x/place", params: { at: 0, page: at } }, more));
    try {
        places.TIMES.retryMs = 60000;
        places.known("emma", 3);
        send("emma", 1, { params: { page: 1, moved: true } });
        await until(() => kept().length === 1, "the first to be kept");
        send("dune", 5);
        send("emma", 2);
        await new Promise((resolve) => setTimeout(resolve, 50));
        assert.ok(!localStorage.getItem(kept()[0]).includes("emma"), "sealed");
        // as after a reload, with what another tab left
        const other = [{ key: "sea", path: "/apps/x/place", params: { page: 9, at: 1 }, revision: 2 }, { key: "emma", path: "/apps/x/place", params: { page: 1, at: 1 } }, { key: "out", path: "//example.com/x", params: { at: 1 } }];
        localStorage.setItem(moqui.scopedKey("moqui.mediaProgress.BOB/tab.old"), await moqui.sealUnsent(JSON.stringify(other)));
        await places.restore();
        assert.equal(kept().length, 1);
        // what the page reads meanwhile is of another device, and not what these went on from
        places.known("emma", 6);
        isGone = false;
        window.dispatchEvent(new Event("online"));
        await until(() => sent.length === 3 && !kept().length, "all to be sent");
        assert.deepEqual(sent.map((one) => [one.page, !!one.waited, one.revision]), [[9, true, 2], [5, false, undefined], [2, false, 3]]);
        assert.ok(sent.slice(1).every((one) => one.device === key));
        // the answer has a question: the revision stays the old one until the person says
        let asked = null;
        conflict = { id: "emma", text: "On your phone you were at chapter 7" };
        send("emma", 4, { onAnswer: (json) => { asked = json; } });
        await until(() => asked, "the answer");
        assert.equal(places.revisionOf("emma"), 7);
        places.settle("emma", 9);
        assert.equal(places.revisionOf("emma"), 9);
        // somebody else signed in, in another tab
        moqui.request = request;
        localStorage.setItem(moqui.scopedKey(moqui.UNSENT_USER), "ANN");
        moqui.request = async () => { sent.push("no"); return {}; };
        send("emma", 5);
        assert.equal(sent.length, 4);
        localStorage.setItem(moqui.scopedKey(moqui.UNSENT_USER), "BOB");
        moqui.removeUnsent();
        assert.equal(moqui.storageKeys(localStorage, "moqui.mediaProgress.").length, 0);
    } finally { moqui.request = request; places.TIMES.retryMs = wait; }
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
    // what is dragged is moved, also when the one before it went meanwhile
    const boxOf = (row) => $("[data-media-row='" + row + "']").getBoundingClientRect();
    await until(() => boxOf(1).right <= innerWidth, "the queue to slide in");
    const handle = $("[data-media-row='2'] .m-media-handle"), over = boxOf(1);
    handle.setPointerCapture = () => null;
    const drag = (type, y) => handle.dispatchEvent(new PointerEvent(type, { bubbles: true, cancelable: true, button: 0, pointerId: 1, clientX: over.left + 20, clientY: y }));
    drag("pointerdown", over.bottom + 5);
    drag("pointermove", over.top + 5);
    media.remove(0);
    await settled();
    drag("pointerup", over.top + 5);
    await settled();
    assert.equal(ids(), "t2 t0");
    media.clear();
    await until(() => !$("[data-media-bar]"), "the bar to go");
    assert.equal(moqui.footHeight, 0);
});

test("kept over a reload are ids, titles and the place, sealed, for this account alone, and nothing after a sign-out", async () => {
    await fresh();
    const request = moqui.request, page = moqui.pageParameters, asked = [], KEY = "moqui.media.BOB";
    let refusal = null;
    moqui.pageParameterNames.x = ["householdPartyId"];
    moqui.request = async (url, { params, pageParameters }) => { asked.push(pageParameters.householdPartyId); if (refusal) throw refusal; return { json: { url: long, line: "Of " + params.id } }; };
    try {
        moqui.pageParameters = { householdPartyId: "JONES_HH" };
        media.play({ items: tracks(3).map(({ id, title, line }) => ({ id, title, line })), start: 1, source: "/apps/x/source" });
        await until(() => state.position > 0 && localStorage.getItem(KEY), "it to be kept");
        media.seek(30);
        media.pause();
        assert.ok(!localStorage.getItem(KEY).includes("Track"), "a title is not in the clear");
        const list = JSON.parse(await moqui.openUnsent(localStorage.getItem(KEY)));
        assert.deepEqual(list.items[1], { id: "t1", kind: "music", title: "Track 1", length: 60, group: null, source: "/apps/x/source", progress: "", page: "", bookmark: "", parameters: { householdPartyId: "JONES_HH" }, speed: 0, isSpeedByHand: false });
        assert.equal(localStorage.getItem(KEY + ".place"), '{"id":"t1","index":1,"position":30}');
        // as a page that loads, of another household: nothing is here yet
        const stored = ["", ".place"].map((name) => [KEY + name, localStorage.getItem(KEY + name)]);
        moqui.pageParameters = { householdPartyId: "OTHER_HH" };
        const reload = async () => { media.clear(); stored.forEach(([key, value]) => localStorage.setItem(key, value)); await media.restore(); };
        refusal = { status: 403 };
        await reload();
        assert.equal(ids(), "t0 t1 t2");
        refusal = { status: 404 };
        await reload();
        assert.equal(ids(), "t0 t2");
        refusal = null;
        await reload();
        assert.equal([state.current.id, state.current.line, state.position, state.isPlaying].join(" "), "t1 Of t1 30 false");
        assert.deepEqual(Array.from(new Set(asked)), ["JONES_HH"]);
        // under a film: both are kept, and the one below is looked at as it comes back
        media.play({ items: [{ id: "film", kind: "video", source: "/apps/x/source" }] });
        const list2 = await until(() => { const text = localStorage.getItem(KEY); return text !== stored[0][1] && text; }, "both to be kept");
        assert.equal(JSON.parse(await moqui.openUnsent(list2)).aside.position, 30);
        stored.splice(0, 2, ...["", ".place"].map((name) => [KEY + name, localStorage.getItem(KEY + name)]));
        media.clear();
        await reload();
        assert.deepEqual([ids(), state.isPlaying, state.aside], ["film", false, "music"]);
        refusal = { status: 404 };
        media.clear();
        await until(() => ids() === "t0 t2", "what is not theirs any more to go");
        assert.equal(state.isPlaying, false);
        media.bindAccount("CAROL");
        assert.equal(localStorage.getItem(KEY), null);
        localStorage.setItem("moqui.media.CAROL", "{}");
        moqui.beforeLogoutHooks.forEach((hook) => hook());
        assert.equal(state.on + " " + Object.keys(localStorage).filter((key) => key.startsWith("moqui.media.")).length, "false 0");
    } finally { moqui.request = request; moqui.pageParameters = page; }
});
