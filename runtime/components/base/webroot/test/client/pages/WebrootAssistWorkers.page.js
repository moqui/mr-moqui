/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
// The card of an agent's workers in the mounted drawer (js/WebrootAssistWorkers.js, docs/ai/Assist.md "Workers"): one card for
// the tasks of a run, live and after a reload; a worker's question under its title; the answer that waits and the three
// choices; a worker's thread with a way back; and the link to one card.
"use strict";
const assist = moqui.assist;
const qvt = moqui.qvt;
const s = assist.state;

let calls = [];
let answers = {};
assist.call = (name, params) => {
    calls.push(Object.assign({ name }, params));
    return Promise.resolve().then(() => (answers[name] ? answers[name](params || {}) : {}));
};
const made = (name) => calls.filter((call) => call.name === name);

const options = qvt.rootOptions({ basePath: "/apps", linkBasePath: "/qapps", appRootPath: "" });
const host = document.createElement("div");
document.body.appendChild(host);
const app = Vue.createApp({ data: options.data, computed: options.computed, methods: options.methods, provide: options.provide,
    template: '<q-layout view="hHh LpR fFf"><m-shell-assist></m-shell-assist><q-page-container><q-page></q-page></q-page-container></q-layout>' });
app.use(Quasar);
Object.keys(qvt.components).forEach((name) => app.component(name, qvt.components[name]));
app.config.globalProperties.moqui = moqui;
assist.vm = app.mount(host);
assist.clientId = "tab-a";
assist.ensureStream = () => {};
assist.focusComposer = () => {};
s.off = { prompts: true };
s.available = true;
s.bootstrap = { agents: [{ agentId: "dev", name: "Dev Assist" }], features: {} };
s.agentId = "dev";

const settle = async () => { for (let i = 0; i < 5; i++) { await Vue.nextTick(); await new Promise((resolve) => setTimeout(resolve, 0)); } };
const $ = (selector, el) => (el || document).querySelector(selector);
const worker = (id) => $('[data-assist-worker="' + id + '"]');
const button = (el, action) => $('[data-assist-action="' + action + '"]', el);
const said = (el) => el.textContent.replace(/\s+/g, " ").trim();

const TO = { modelId: "c", name: "Claude Sonnet", at: "Anthropic (api.anthropic.com)", local: false };
const ANSWER = { text: "Three <b>people</b>\nof <script>alert(1)</script> them", shown: "mark", to: TO, images: [], until: Date.UTC(2026, 11, 24, 12) };
const task = (id, more) => Object.assign({ taskId: id, title: "Task " + id, agentName: "Explore", managerRunId: "R1", runId: "W" + id, conversationId: "C" + id, turn: 1, state: "working",
    cause: null, waitsFor: null, lastLine: null, seconds: 130, spend: [{ modelId: "q", inputTokens: 4000, outputTokens: 120 }], model: { name: "Qwen4", local: true },
    fellBackFrom: null, answer: null, delivery: null, sentAs: null }, more);
const THREE = [task("1", { lastLine: "search orders", fellBackFrom: "big" }), task("2", { waitsFor: "question" }), task("3", { state: "completed", delivery: "with-user", answer: ANSWER })];
const QUESTION = { questionId: "Q1", runId: "W2", text: "Which store?", options: ["A", "B"], freeText: false };
const conversation = (tasks, more) => Object.assign({ conversation: { conversationId: "C0", title: "The move", agentId: "dev" },
    activeRun: { runId: "R1", state: "TASK_STATE_INPUT_REQUIRED", pauseKind: "AgpsWorker", lastEventSeq: 10 }, runs: [],
    items: [{ messageId: "M1", seq: 1, role: "user", runId: "R1", parts: [{ kind: "text", text: "Plan it" }] }, { messageId: "M2", seq: 2, role: "assistant", runId: "R1", parts: [{ kind: "text", text: "They are at it." }] }],
    tasks, pending: { questions: [QUESTION] } }, more);
const open = async (tasks, more) => {
    calls = [];
    s.error = "";
    answers = { conversation: () => conversation(tasks, more) };
    await assist.load("C0");
    assist.openDrawer();
    await settle();
};

test("one card for the tasks of a run: each worker's state, line, time, spend and model; a question under its title; a finished one is one line", async () => {
    await open(THREE.concat(task("4", { state: "completed", delivery: "withheld", sentAs: "done", timedOut: true })));
    assert.equal(document.querySelectorAll('[data-assist-card="workers"]').length, 1);
    assert.equal(said($("#m-assist-status")), "A worker waits for you");
    const one = said(worker("1"));
    assert.ok(/Task 1Working/.test(one) && /Explore · 2 min · 4,120 tokens · Qwen4 \(fallback\)/.test(one) && /search orders/.test(one), one);
    assert.ok(button(worker("1"), "worker-stop") && button(worker("1"), "worker-open"));
    // the question is here alone, in the card it has anywhere
    assert.equal(document.querySelectorAll('[data-question-id="Q1"]').length, 1);
    assert.ok($('[data-question-id="Q1"]', worker("2")) && /Waits for you/.test(said(worker("2"))));
    const done = worker("4");
    assert.ok(/Task 4Done/.test(said(done)) && !button(done, "worker-stop"));
    assert.equal(said($("[data-assist-worker-sent]", done)), "The time to decide ran out, so Dev Assist was told only that it is done");
    // what a worker does now comes live, and a change is read with the conversation
    assert.deepEqual(assist.apply(s.convo, "R1", { type: "worker.step", payload: { workerRunId: "W1", line: "read order 7" } }, {}), []);
    await settle();
    assert.equal(said($("[data-assist-worker-line]", worker("1"))), "read order 7");
    ["worker.ended", "worker.sent", "worker.working"].forEach((type) => assert.deepEqual(assist.apply(s.convo, "R1", { type, payload: {} }, {}), [{ kind: "refresh" }]));
    button(worker("1"), "worker-stop").click();
    await settle();
    assert.deepEqual(made("cancel"), [{ name: "cancel", runId: "W1" }]);
    // a run that ended has its card above its last line, and one whose messages are not loaded shows what is open
    const ended = assist.workers.rowsWith({ tasks: [task("5", { state: "failed" })] }, [{ key: "a", kind: "text", runId: "R1" }, { key: "d", kind: "done", runId: "R1" }]);
    assert.deepEqual(ended.map((row) => row.kind), ["text", "workers", "done"]);
    assert.deepEqual(assist.workers.rowsWith({ tasks: [task("6"), task("7", { state: "failed" })] }, []).map((row) => row.tasks.length), [1]);
});

test("an answer that waits is whole and plain text, says where it would go, and goes as the user says: as it is, as their text, or as done", async () => {
    await open(THREE);
    const box = () => $("[data-assist-worker-answer]", worker("3"));
    const text = $(".m-assist-worker-text", box());
    assert.equal(text.textContent, ANSWER.text);
    assert.ok(!$("b, script", text) && text.tabIndex === 0 && text.getAttribute("role") === "region");
    assert.equal(said($("[data-assist-worker-to]", box())), "Dev Assist runs on Claude Sonnet, at Anthropic (api.anthropic.com). This answer has not been sent there.");
    assert.ok(/If you do not decide by .*2026.*, Dev Assist is told only that it is done/.test(said($("[data-assist-worker-until]", box()))));
    // a long one scrolls in its box until all of it is asked for
    assert.ok(!button(box(), "worker-all"));
    await open([task("3", { state: "completed", answer: Object.assign({}, ANSWER, { text: "One more line\n".repeat(40) }) })]);
    const long = () => $(".m-assist-worker-text", box());
    assert.ok(long().scrollHeight > long().clientHeight);
    button(box(), "worker-all").click();
    await settle();
    assert.ok(long().scrollHeight <= long().clientHeight + 1);
    await open(THREE);
    // a text begun from it
    button(box(), "worker-edit").click();
    await settle();
    const area = $("[data-assist-worker-text] textarea, textarea[data-assist-worker-text]", box());
    assert.equal(area.value, ANSWER.text);
    area.value = "Three";
    area.dispatchEvent(new Event("input", { bubbles: true }));
    await settle();
    // what is typed stays while the conversation is read again
    await assist.load("C0");
    await settle();
    answers.taskAnswer = () => ({ taskId: "3", sentAs: "edit" });
    button(box(), "worker-send-edit").click();
    await settle();
    assert.deepEqual(made("taskAnswer"), [{ name: "taskAnswer", taskId: "3", as: "edit", shown: "mark", text: "Three" }]);
    assert.ok(!box() && /You sent your own text of its answer/.test(said(worker("3"))));
    for (const [action, as] of [["worker-send", "send"], ["worker-done", "done"]]) {
        await open(THREE);
        button(box(), action).click();
        await settle();
        assert.deepEqual(made("taskAnswer"), [{ name: "taskAnswer", taskId: "3", as, shown: "mark" }]);
    }
    // decided elsewhere: the server says so, and the card shows how
    await open(THREE);
    answers.taskAnswer = () => Promise.reject({ status: 409, errors: "this was decided already" });
    answers.conversation = () => conversation([THREE[0], THREE[1], task("3", { state: "completed", delivery: "delivered", sentAs: "send" })]);
    button(box(), "worker-send").click();
    await new Promise((resolve) => setTimeout(resolve, 200));
    await settle();
    assert.equal(s.error, "this was decided already");
    assert.ok(!box() && /You sent its answer/.test(said(worker("3"))));
    const says = (to) => assist.workers.goesTo({ to }, assist.namedLabels());
    assert.ok(/which is on this site now/.test(says(Object.assign({}, TO, { local: true }))));
    assert.equal(says(null), "Where it would go could not be read now.");
});

test("a worker's thread is read in place with a way back to its card, and a link opens a conversation at one card", async () => {
    await open(THREE);
    const child = { conversation: { conversationId: "C3", title: "Task 3", agentId: "explore", openedFrom: { conversationId: "C0", title: "The move", taskId: "3", taskTitle: "Task 3" } }, items: [], tasks: [], pending: {} };
    answers.conversation = (params) => (params.conversationId === "C3" ? child : conversation(THREE));
    button(worker("3"), "worker-open").click();
    await settle();
    assert.ok(!$("#m-assist-composer") && said($("#m-assist-worker-bar")).startsWith("You read the thread of a worker: Task 3"));
    button(document, "worker-back").click();
    await new Promise((resolve) => setTimeout(resolve, 120));
    await settle();
    assert.ok($("#m-assist-composer") && document.activeElement === worker("3"));
    assert.deepEqual(assist.workers.linkOf("/qapps?assist=C0&assistTask=3"), { conversationId: "C0", taskId: "3" });
    assert.equal(assist.workers.linkOf("/qapps/tools?x=1"), null);
    // another user's, or one that is gone: the server's refusal, and nothing of it
    assist.newConversation();
    answers.conversation = () => Promise.reject({ status: 404, errors: "there is no conversation C0" });
    await assist.workers.openAt("C0", "3");
    await settle();
    assert.equal(s.error, "there is no conversation C0");
    assert.ok(!worker("3") && !s.convo.conversationId);
});
