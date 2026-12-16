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
    assert.ok(moqui.told.includes("Ann asked about it"), "the sharer is told at once: " + moqui.told);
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
    // and the next share in the call starts so
    commands.length = 0;
    state.stage = { kind: null, callLegId: null, requests: [] };
    call.stageFrame({ revision: 7, stage: { kind: "screen", callLegId: "L1", requests: [], assistLook: "on" } });
    assert.deepEqual(commands.filter((one) => one.action === "assistLook").map((one) => one.mode), ["off"]);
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

test("everyone in the call reads who was looked at, for whom and when, once each", () => {
    sharing("on");
    const at = new Date(2026, 11, 16, 14, 5).getTime();
    moqui.told = null;
    for (const id of ["1", "1", "2"]) call.lookFrame({ action: "looked", id, leg: id === "2" ? "L1" : "L2", of: "Bob", by: "Ann", at });
    const time = new Date(at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
    assert.deepEqual(state.looks.map(call.lookText), [time + ": Assist looked at the screen of Bob, Ann asked", time + ": Assist looked at your screen, Ann asked"]);
    assert.equal(moqui.told, time + ": Assist looked at the screen of Bob, Ann asked", "told at once too; the sharer was as it was taken");
    clearInterval(painting);
});
