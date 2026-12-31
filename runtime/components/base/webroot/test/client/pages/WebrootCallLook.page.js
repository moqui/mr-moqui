// Assist's one picture of a shared screen (js/WebrootCallLook.js, docs/ai/Assist.md A shared screen), from the sharer's page with
// a fake track: taken only when the server asks this page, for the share that is there, and never once its user said no.
const call = moqui.call;
const state = call.state;

const canvas = document.createElement("canvas");
Object.assign(canvas, { width: 3200, height: 1600 });
const paint = () => {
    const ctx = canvas.getContext("2d");
    ctx.fillStyle = "#c02010";
    ctx.fillRect(0, 0, 3200, 1600);
};
paint();
const track = canvas.captureStream(10).getVideoTracks()[0];
const painting = setInterval(paint, 100);

const posted = [];
call.request = (name, params) => {
    posted.push({ name, fields: Object.fromEntries(params.entries()) });
    return Promise.resolve({ taken: true });
};
const commands = [];
call.send = (frame) => commands.push(frame);
call.pc = {};
moqui.notifyMessages = (list) => (moqui.told = list[0].message);
const notices = [];
window.Quasar = { Notify: { create: (notice) => { notices.push(notice); return () => { notices.splice(notices.indexOf(notice), 1); notice.onDismiss(); }; } } };
const sharing = (assistLook) => {
    Object.assign(state, { current: "C1", legId: "L1", sharing: true, lookOff: false, looks: [],
        stage: { kind: "screen", callLegId: "L1", requests: [], assistLook } });
    call.screenStream = new MediaStream([track]);
    posted.length = 0;
};
const asked = { rtc: "assistLook", action: "ask", callSessionId: "C1", leg: "L1", runId: "R1", requestId: "look:cC1:L1:5:t1@9", by: "Ann" };

test("the sharer's page draws one frame of its share, scaled, and posts it to the run that asked", async () => {
    sharing("on");
    await call.lookFrame(asked);
    assert.equal(posted.length, 1, "one picture a request");
    const { name, fields } = posted[0];
    assert.equal(name, "answerAssistLook");
    assert.deepEqual([fields.runId, fields.requestId, fields.problem], ["R1", asked.requestId, undefined]);
    const bitmap = await createImageBitmap(fields.frameFile);
    assert.deepEqual([bitmap.width, bitmap.height], [2576, 1288]);
    assert.deepEqual([moqui.told, notices.length], [undefined, 0], "nothing is said of a picture before the server has it");
    assert.equal(track.readyState, "live", "the share goes on");
});

test("no picture without a share, once its user said no, or for another leg", async () => {
    sharing("on");
    await call.lookFrame({ ...asked, leg: "L2" });
    assert.equal(posted.length, 0, "another page's");
    sharing("off");
    await call.lookFrame(asked);
    assert.deepEqual([posted[0].fields.problem, posted[0].fields.frameFile], ["off", undefined]);
    sharing("on");
    // said no here, though the server has not heard it yet
    call.setLook(false);
    assert.deepEqual(commands.map((one) => [one.rtc, one.action, one.mode]), [["stage", "assistLook", "off"]]);
    await call.lookFrame(asked);
    assert.equal(posted[0].fields.problem, "off");
    // and is told again while its share says on
    commands.length = 0;
    state.stage = { kind: null, callLegId: null, requests: [] };
    call.stageFrame({ revision: 7, stage: { kind: "screen", callLegId: "L1", requests: [], assistLook: "on" } });
    assert.deepEqual(commands.filter((one) => one.action === "assistLook").map((one) => one.mode), ["off"]);
    call.stageFrame({ revision: 8, stage: { kind: "screen", callLegId: "L1", requests: [], assistLook: "off" } });
    assert.equal(state.lookOff, false, "the server keeps it now: a yes on another page of theirs holds here too");
    sharing("on");
    call.screenStream = null;
    await call.lookFrame(asked);
    assert.equal(posted[0].fields.problem, "gone");
});

test("a frame that does not come is said, not waited for", async () => {
    sharing("on");
    const none = document.createElement("canvas").captureStream(0).getVideoTracks()[0];
    call.screenStream = new MediaStream([none]);
    const warn = console.warn;
    console.warn = () => {};
    moqui.callLook.wait = 60;
    try {
        await call.lookFrame(asked);
    } finally {
        console.warn = warn;
    }
    assert.equal(posted[0].fields.problem, "failed");
});

// Watching a call: this page is asked for pictures of what it shows, one each `every`
const watching = (more) => {
    sharing(undefined);
    commands.length = 0;
    moqui.callLook.wait = 3500;
    moqui.callLook.every = 30;
    state.localStream = new MediaStream([track]);
    state.cameraOff = false;
    Object.assign(state.captions, { assistWatch: true, myWatch: true, watched: null }, more);
};
const pictures = () => commands.filter((one) => one.rtc === "assistPicture");
const until = async (done) => { for (let i = 0; i < 200 && !done(); i++) await new Promise((resolve) => setTimeout(resolve, 20)); assert.ok(done(), "in time"); };
const pause = () => new Promise((resolve) => setTimeout(resolve, 150));

test("asked for pictures, the page sends small ones of what was asked until it is told to rest", async () => {
    watching();
    await call.watchFrame({ rtc: "assistWatch", action: "from", leg: "L2", what: "screen" });
    assert.equal(state.captions.watched, null, "another page's");
    await call.watchFrame({ rtc: "assistWatch", action: "from", leg: "L1", what: "screen" });
    await until(() => pictures().length >= 2);
    const { jpeg, ...frame } = pictures()[0];
    assert.deepEqual(frame, { rtc: "assistPicture", callSessionId: "C1", callLegId: "L1", what: "screen" });
    const bitmap = await createImageBitmap(await (await fetch("data:image/jpeg;base64," + jpeg)).blob());
    assert.deepEqual([bitmap.width, bitmap.height], [1600, 800]);
    await call.watchFrame({ rtc: "assistWatch", action: "from", leg: "L1", what: "camera" });
    await until(() => pictures().at(-1).what === "camera");
    call.watchFrame({ rtc: "assistWatch", action: "rest", leg: "L1" });
    const sent = pictures().length;
    await pause();
    assert.deepEqual([pictures().length, state.captions.watched], [sent, null]);
});

test("a no holds on the page at once, and nothing is sent of a camera that is off or when no host lets it watch", async () => {
    watching();
    await call.watchFrame({ rtc: "assistWatch", action: "from", leg: "L1", what: "camera" });
    await until(() => pictures().length >= 1);
    const asked = call.request;
    // the server does not answer yet
    call.request = () => new Promise(() => {});
    call.allowWatch(false);
    let sent = pictures().length;
    await call.watchFrame({ rtc: "assistWatch", action: "from", leg: "L1", what: "camera" });
    await pause();
    assert.deepEqual([pictures().length, state.captions.watched], [sent, null]);
    call.request = asked;
    for (const [captions, off] of [[{}, true], [{ assistWatch: false }, false]]) {
        watching(captions);
        state.cameraOff = off;
        await call.watchFrame({ rtc: "assistWatch", action: "from", leg: "L1", what: "camera" });
        await pause();
        assert.equal(pictures().length, 0);
    }
    // the notice of the captions says that no host lets it any more
    watching();
    await call.watchFrame({ rtc: "assistWatch", action: "from", leg: "L1", what: "camera" });
    call.onCaption({ rtc: "captions", state: "on", assist: true, assistLive: true });
    assert.deepEqual([state.captions.assistWatch, state.captions.watched], [false, null]);
});

const time = new Date(2026, 11, 16, 14, 5).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
const looked = (id, leg) => ({ id, leg, of: "Bob", by: "Ann", at: new Date(2026, 11, 16, 14, 5).getTime() });

test("everyone in the call reads who was looked at, for whom and when, once each; who joins later reads the earlier ones", () => {
    sharing("on");
    for (const id of ["1", "1"]) call.lookFrame({ action: "looked", ...looked(id, "L2") });
    const other = time + ": Assist looked at the screen of Bob, Ann asked";
    assert.equal(moqui.told, other);
    moqui.told = null;
    call.lookFrame({ action: "looks", looks: [looked("0", "L2"), looked("1", "L2")] });
    assert.deepEqual(state.looks.map(call.lookText), [other, other]);
    assert.equal(moqui.told, null, "an earlier one is no news");
});

test("the one whose screen it was is told until they say OK, and outside the page when they do not see it", () => {
    sharing("on");
    const outside = [];
    window.moquiDesktop = { windowSeen: () => false, notify: (one) => outside.push(one.title) };
    try {
        call.lookFrame({ action: "looked", ...looked("3", "L1") });
        call.lookFrame({ action: "looked", ...looked("4", "L1") });
    } finally {
        delete window.moquiDesktop;
    }
    const mine = time + ": Assist looked at your screen, Ann asked";
    assert.equal(notices.length, 1, "one notice for both");
    assert.deepEqual([notices[0].message, notices[0].timeout, notices[0].caption], [mine, 0, "2 pictures since you last said OK"]);
    assert.deepEqual(outside, [mine, mine]);
    notices[0].onDismiss();
    notices.length = 0;
    call.lookFrame({ action: "looked", ...looked("5", "L1") });
    assert.deepEqual([notices[0].caption, outside.length], [undefined, 2], "read: counted anew");
    clearInterval(painting);
});
