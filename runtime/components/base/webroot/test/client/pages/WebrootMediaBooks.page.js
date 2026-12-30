/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
// The player with books: parts, chapters, the sleep timer, places, and what is set aside for them. mediaPlayer.js has the sounds and the page.
"use strict";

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

test("a pause always pauses, from whatever side, and in the last minute of the sleep timer five more wait until it plays again", async () => {
    await fresh();
    const setHandler = navigator.mediaSession.setActionHandler, handlers = {};
    navigator.mediaSession.setActionHandler = (name, run) => { handlers[name] = run; };
    try {
        media.play({ items: [{ id: "b", kind: "book", source: () => long }] });
        const el = await until(() => state.position > 0 && audios().find((one) => !one.paused), "it to play");
        const call = (kind) => () => moqui.sound.claim({ kind, pause: () => null, resume: () => null });
        const pauses = { bar: () => $("[data-media-play]").click(), headset: () => handlers.pause({ action: "pause" }), stop: () => handlers.stop({ action: "stop" }), "headphones out": () => el.pause(),
            // while it waits for more of its file
            buffering: () => { state.status = "loading"; el.pause(); }, ring: call("ring"), call: call("call") };
        for (const [name, pause] of Object.entries(pauses)) {
            media.setSleep({ minutes: 0.5 });
            const claim = pause();
            await until(() => !state.isPlaying && el.paused, "a pause by " + name);
            const left = media.sleepLeft();
            assert.ok(left > 325 && left <= 330, name + ": " + left);
            await new Promise((resolve) => setTimeout(resolve, 20));
            assert.equal(media.sleepLeft(), left, "it waits");
            if (claim) claim.release(false);
            media.resume();
            await until(() => state.isPlaying && !el.paused, "it to go on after " + name);
            assert.ok(media.sleepLeft() > 320 && state.sleep.held === null);
        }
        for (const press of [() => handlers.seekforward({}), () => handlers.play({}), () => media.setVolume(0.5)]) {
            media.setSleep({ minutes: 0.5 });
            press();
            assert.ok(state.isPlaying && media.sleepLeft() > 325);
        }
        // a call of an hour takes nothing of the timer
        const now = Date.now;
        try {
            media.setSleep({ minutes: 10 });
            const claim = call("ring")();
            await until(() => !state.isPlaying, "the ring");
            Date.now = () => now() + 3600000;
            claim.release();
            await until(() => state.isPlaying, "it to go on by itself");
            assert.ok(media.sleepLeft() > 595, "left: " + media.sleepLeft());
        } finally { Date.now = now; }
        media.setSleep(null);
        media.setVolume(1);
    } finally { media.clear(); navigator.mediaSession.setActionHandler = setHandler; }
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
        // a page with the list of them hears that it is kept
        const heard = await until(() => told.find((event) => event.type === "bookmark"), "it to be kept");
        assert.deepEqual([heard.item.id, heard.item.group.id, heard.position], ["c1", "sea", 50]);
        refusal = { status: 404 };
        media.bookmark();
        await until(() => state.message === "The bookmark could not be kept", "the refusal");
        $("[data-media-chapters-button]").click();
        (await until(() => $("[data-media-chapter='0']"), "the chapters")).click();
        await until(() => !$("[data-media-chapter]"), "the list to close");
        assert.deepEqual([state.current.id, state.position < 1], ["c0", true]);
    } finally { media.clear(); moqui.request = request; }
});

test("a place past the end of its file is not left, nor told anew, before the person goes on", async () => {
    await fresh();
    media.play({ items: [{ id: "a", kind: "book", source: () => ({ url: short, start: 50 }) }, { id: "b", kind: "book", source: () => long }] });
    await until(() => state.message, "the word on it");
    assert.equal([state.isPlaying, state.current.id, state.position, told.length].join(), "false,a,50,0");
    media.resume();
    await until(() => told.length, "the start of the part");
    assert.ok(told[0].type === "start" && told[0].item.id === "a" && told[0].position < 0.9);
    media.clear();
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
