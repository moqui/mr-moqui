/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
// Talking in the mounted drawer (js/WebrootAssistLive.js, docs/ai/Assist.md "Talking") with a stand-in microphone, player and
// socket: when it is offered, what goes to the server, a request sent as a turn, the voice stopped, and what stays in the thread.
"use strict";
const assist = moqui.assist;
const qvt = moqui.qvt;
const s = assist.state;

let calls = [];
let answers = {};
assist.call = (name, params) => {
    calls.push(Object.assign({ name }, params));
    return Promise.resolve().then(() => (answers[name] ? answers[name](params) : {}));
};
const made = (name) => calls.filter((call) => call.name === name);

// the browser's side
let mic = null;
let played = [];
let silenced = 0;
let left = 0;
moqui.speech = Object.assign({}, moqui.speech, {
    microphone: (onSamples) => Promise.resolve(mic = { say: onSamples, stopped: false, stop() { this.stopped = true; } }),
    player: () => ({ play: (samples) => played.push(samples.length), left: () => left, silence: () => { silenced++; }, close() {} })
});
let socket = null;
moqui.openSocket = (url) => (socket = { url, readyState: 1, sent: [], send(data) { this.sent.push(data); }, close() { this.readyState = 3; } });
const say = (message) => socket.onmessage({ data: JSON.stringify(message) });
const speech = (reply, samples) => {
    const data = new DataView(new ArrayBuffer(4 + samples * 2));
    data.setUint32(0, reply, true);
    socket.onmessage({ data: data.buffer });
};
const told = () => socket.sent.filter((data) => typeof data === "string").map((data) => JSON.parse(data));
const sounds = () => socket.sent.filter((data) => typeof data !== "string");

const options = qvt.rootOptions({ basePath: "/apps", linkBasePath: "/qapps", appRootPath: "" });
const host = document.createElement("div");
document.body.appendChild(host);
const app = Vue.createApp({ data: options.data, computed: options.computed, methods: options.methods, provide: options.provide,
    template: '<q-layout view="hHh LpR fFf"><q-header><div style="height:50px"></div></q-header><m-shell-assist></m-shell-assist><q-page-container><q-page></q-page></q-page-container></q-layout>' });
app.use(Quasar);
Object.keys(qvt.components).forEach((name) => app.component(name, qvt.components[name]));
app.config.globalProperties.moqui = moqui;
assist.vm = app.mount(host);
assist.ensureStream = () => {};
assist.focusComposer = () => {};
assist.refresh = () => {};
s.off = { prompts: true };
s.available = true;

const settle = () => settled(5);
const $ = (selector) => document.querySelector(selector);
const spoken = () => Array.from(document.querySelectorAll('[data-assist-item="spoken"]')).map((el) => el.dataset.by + ": " + el.querySelector("span.col").textContent);
const open = async (live) => {
    // ends the talk of the test before
    assist.newConversation();
    calls = []; answers = {}; played = []; silenced = 0; left = 0; socket = null; mic = null;
    s.bootstrap = { agents: [{ agentId: "assist", name: "Assist", startPath: "/apps" }], features: { live } };
    s.agentId = "assist";
    s.error = "";
    assist.newConversation();
    assist.openDrawer();
    await settle();
};
const begin = async () => {
    $("#m-assist-talk").click();
    await settle();
    socket.onopen();
    say({ type: "loading" });
    say({ type: "ready" });
    await settle();
};

test("offered where the server has a voice; the microphone goes to the server once it is ready", async () => {
    await open(false);
    assert.equal($("#m-assist-talk") === null, true);
    await open(true);
    $("#m-assist-talk").click();
    await settle();
    assert.equal(socket.url.endsWith("/assist/live"), true);
    socket.onopen();
    assert.deepEqual(told(), [{ type: "start" }]);
    mic.say(new Float32Array(1024).fill(0.5));
    assert.equal(sounds().length, 0);
    say({ type: "ready" });
    mic.say(new Float32Array(1024).fill(0.5));
    assert.equal(sounds()[0].length, 2048);
    assert.equal(sounds()[0][1], 0x40);
    await settle();
    $('[data-assist-action="talk-mute"]').click();
    mic.say(new Float32Array(1024).fill(0.5));
    assert.equal(Array.from(sounds()[1]).every((byte) => byte === 0), true);
    $("#m-assist-talk").click();
    await settle();
    assert.equal(mic.stopped && socket.readyState === 3 && $("#m-assist-talking") === null, true);
});

test("a request is a turn marked heard, never a command; stopping and refusals are told", async () => {
    await open(true);
    await begin();
    answers.turn = () => ({ conversationId: "C1", runId: "R1", state: "TASK_STATE_WORKING" });
    say({ type: "reply", reply: 1 });
    say({ type: "text", reply: 1, delta: "Let me look." });
    say({ type: "ask", call: 1, kind: "task", text: "/new orders of today", with: 1 });
    await settle();
    assert.deepEqual(assist.threadRows(s.convo).map((row) => row.text), ["new orders of today", "Let me look."], "what the voice said to it comes after it");
    assert.deepEqual(made("turn").map((call) => call.text), ["new orders of today"]);
    assert.equal(s.convo.items[0].heard, true);
    assert.deepEqual(told().slice(-1)[0], { type: "asked", call: 1, runId: "R1" });
    answers.cancel = () => ({ state: "TASK_STATE_CANCELED" });
    say({ type: "ask", call: 2, kind: "cancel", text: "stop" });
    await settle();
    assert.equal(made("cancel").length, 1);
    assert.deepEqual(told().slice(-1)[0], { type: "done", call: 2, text: "It is stopped." });
    answers.turn = () => Promise.reject({ errors: "Too many" });
    say({ type: "ask", call: 3, kind: "task", text: "more" });
    await settle();
    assert.deepEqual(told().slice(-1)[0], { type: "refused", call: 3, text: "Too many" });
});

test("the voice stops as it is talked over, and is told when it was heard to its end", async () => {
    await open(true);
    await begin();
    say({ type: "reply", reply: 1 });
    say({ type: "text", reply: 1, delta: "Forty orders" });
    speech(1, 480);
    say({ type: "stop", reply: 1 });
    speech(1, 480);
    say({ type: "spoken", reply: 1 });
    say({ type: "reply", reply: 2 });
    say({ type: "text", reply: 2, delta: "Yes." });
    say({ type: "written", reply: 2 });
    speech(2, 240);
    say({ type: "spoken", reply: 2 });
    await new Promise((resolve) => setTimeout(resolve, 20));
    assert.deepEqual(played, [480, 240]);
    assert.equal(silenced, 1);
    assert.deepEqual(told().filter((one) => one.type === "heard"), [{ type: "heard", reply: 2 }]);
    await settle();
    assert.deepEqual(spoken(), ["voice: Forty orders…", "voice: Yes."]);
});

test("what was said stays in its place, once, as the server has it", async () => {
    await open(true);
    await begin();
    say({ type: "said", text: "Good morning" });
    say({ type: "reply", reply: 1 });
    say({ type: "text", reply: 1, delta: "Good morning!" });
    say({ type: "written", reply: 1 });
    const item = (id, seq, role) => ({ messageId: id, seq, role, runId: "R1", parts: [{ part: 1, kind: "text", text: id }] });
    assist.snapshot(s.convo, { conversation: { conversationId: "C1", agentId: "assist" }, runs: [], pending: {}, items: [item("M1", 1, "user"), item("M2", 2, "assistant")],
        spoken: [{ id: "S1", by: "user", text: "Good morning", afterSeq: 0 }, { id: "S2", by: "voice", text: "It is done.", afterSeq: 1 }] }, { clientId: "tab-a" });
    const rows = assist.threadRows(s.convo).filter((row) => row.kind !== "done").map((row) => row.text);
    assert.deepEqual(rows, ["Good morning", "Good morning!", "M1", "It is done.", "M2"]);
});

// a stream whose one frame is drawn on a canvas, and what was asked of the browser
let asked = [];
const streamOf = (what) => {
    asked.push(what);
    const canvas = document.createElement("canvas");
    canvas.width = 1280; canvas.height = 720;
    canvas.getContext("2d").fillRect(0, 0, 1280, 720);
    const stream = canvas.captureStream(10);
    streamOf.draw = setInterval(() => canvas.getContext("2d").fillRect(0, 0, 1280, 720), 50);
    streamOf.last = stream;
    return Promise.resolve(stream);
};
const until = async (what) => { for (let i = 0; i < 150 && !what(); i++) await new Promise((resolve) => setTimeout(resolve, 20)); assert.equal(!!what(), true); };
const ended = () => streamOf.last.getTracks().every((track) => track.readyState === "ended");

test("a voice that sees is shown the camera or the screen, until it is turned off or the screen is kept from AI", async () => {
    const media = navigator.mediaDevices;
    media.getUserMedia = () => streamOf("camera");
    media.getDisplayMedia = () => streamOf("screen");
    await open(true);
    await begin();
    assert.equal($('[data-assist-action="talk-camera"]') === null, true, "one that does not see is shown nothing");
    s.bootstrap.features.liveSees = true;
    await settle();
    $('[data-assist-action="talk-camera"]').click();
    await until(() => sounds().length);
    // its size as the server reads it: a JPEG no larger than the model looks at, right after its message
    const picture = sounds()[0];
    assert.deepEqual([picture[0], picture[1]], [0xff, 0xd8]);
    assert.deepEqual(JSON.parse(socket.sent[socket.sent.indexOf(picture) - 1]), { type: "picture" });
    const bitmap = await createImageBitmap(new Blob([picture], { type: "image/jpeg" }));
    assert.deepEqual([bitmap.width, bitmap.height], [672, 378]);
    const camera = streamOf.last;
    $('[data-assist-action="talk-screen"]').click();
    await until(() => s.talk.showing === "screen");
    assert.deepEqual(asked, ["camera", "screen"]);
    assert.equal(camera.getTracks().every((track) => track.readyState === "ended"), true);
    assert.deepEqual(told().slice(-1)[0], { type: "unseen" });
    const before = sounds().length;
    await until(() => sounds().length > before);
    const wide = await createImageBitmap(new Blob([sounds().at(-1)], { type: "image/jpeg" }));
    assert.deepEqual([wide.width, wide.height], [1280, 720], "a screen keeps its small print");
    // on a screen kept from AI it sees nothing, and again after
    const pageAiOff = assist.pageAiOff;
    assist.pageAiOff = () => true;
    const kept = sounds().length;
    await until(() => told().slice(-1)[0].type === "unseen");
    assert.equal(sounds().length, kept);
    assist.pageAiOff = pageAiOff;
    await until(() => sounds().length > kept);
    $("#m-assist-talk").click();
    await settle();
    assert.equal(ended() && s.talk.showing === "", true);
    clearInterval(streamOf.draw);
});

test("it ends with the reason shown, and with another conversation in the drawer", async () => {
    await open(true);
    await begin();
    say({ type: "end", reason: "quiet", text: "Nothing was said for a while" });
    await settle();
    assert.equal($("#m-assist-error").textContent, "Nothing was said for a while");
    assert.equal(s.talk.on, false);
    await begin();
    assist.newConversation();
    assert.equal(s.talk.on || !mic.stopped, false);
});
