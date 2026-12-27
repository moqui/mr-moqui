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
// dialogs, menus and the drawer open and close at once
[Quasar.QDialog, Quasar.QMenu].forEach((one) => { one.props.transitionDuration.default = 0; });
document.head.appendChild(document.createElement("style")).textContent = ".q-drawer, .q-header, .q-page-container { transition: none !important; }";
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

// a timer of 0 ms, asked for out of a message: the browser holds back for 4 ms those that timers ask for one after another
const tick = () => new Promise((resolve) => { const { port1, port2 } = new MessageChannel(); port1.onmessage = () => { port1.close(); setTimeout(resolve, 0); }; port2.postMessage(0); });
const settle = async () => { for (let i = 0; i < 5; i++) { await Vue.nextTick(); await tick(); } };
// for what comes a moment later; the check after it says what is wrong when it does not come
const until = async (check) => { for (let i = 0; i < 200 && !check(); i++) await new Promise((resolve) => setTimeout(resolve, 10)); await settle(); };
const $ = (selector, el) => (el || document).querySelector(selector);
const worker = (id) => $('[data-assist-worker="' + id + '"]');
const button = (el, action) => $('[data-assist-action="' + action + '"]', el);
const said = (el) => el.textContent.replace(/\s+/g, " ").trim();

const TO = { modelId: "c", name: "Claude Sonnet", at: "Anthropic (api.anthropic.com)", local: false };
const ANSWER = { text: "Three <b>people</b>\nof <script>alert(1)</script> them", shown: "mark", to: TO, images: [], until: Date.UTC(2026, 11, 24, 12) };
const task = (id, more) => Object.assign({ taskId: id, toolCallId: "call" + id, title: "Task " + id, agentName: "Explore", managerRunId: "R1", runId: "W" + id, conversationId: "C" + id, turn: 1, state: "working",
    cause: null, waitsFor: null, lastLine: null, seconds: 130, spend: [{ modelId: "q", inputTokens: 4000, outputTokens: 120 }], model: { name: "Qwen4", local: true },
    fellBackFrom: null, answer: null, delivery: null, sentAs: null }, more);
const THREE = [task("1", { lastLine: "search orders", fellBackFrom: "big" }), task("2", { waitsFor: "question" }), task("3", { state: "completed", delivery: "with-user", answer: ANSWER })];
const QUESTION = { questionId: "Q1", runId: "W2", text: "Which store?", options: ["A", "B"], freeText: false };
const conversation = (tasks, more) => Object.assign({ conversation: { conversationId: "C0", title: "The move", agentId: "dev" },
    activeRun: { runId: "R1", state: "TASK_STATE_INPUT_REQUIRED", pauseKind: "AgpsWorker", lastEventSeq: 10 }, runs: [],
    items: [{ messageId: "M1", seq: 1, role: "user", runId: "R1", parts: [{ kind: "text", text: "Plan it" }] }, { messageId: "M2", seq: 2, role: "assistant", runId: "R1", parts: [{ kind: "text", text: "They are at it." },
        { kind: "tool-call", toolCallId: "call1", name: "delegate_task", title: "delegate_task · explore: Task 1" }, { kind: "tool-call", toolCallId: "other", name: "search", title: "search · stores" }] }],
    tasks, pending: { questions: [QUESTION] } }, more);
// the drawer is in its place a frame after it opens
const inPlace = async () => {
    for (let i = 0; i < 200; i++) {
        const box = $("#m-assist-drawer").getBoundingClientRect();
        if (box.width > 0 && box.right <= innerWidth + 1) return;
        await new Promise((resolve) => setTimeout(resolve, 10));
    }
};
const open = async (tasks, more) => {
    calls = [];
    s.error = "";
    answers = { conversation: () => conversation(tasks, more) };
    await assist.load("C0");
    assist.openDrawer();
    await settle();
    await inPlace();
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
    // the call that gave a task is said by the card alone
    assert.ok(/search · stores/.test(document.body.textContent) && !/delegate_task/.test(document.body.textContent));
    // an answer the agent ended before it had it was not sent
    assert.equal(assist.workers.sentOf(task("8", { state: "completed", delivery: "disposed" }), assist.namedLabels()), "Its answer was not sent on");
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
    // the three look alike, and none has the focus by itself
    const looks = ["worker-send", "worker-edit", "worker-done"].map((action) => button(box(), action).className.replace(/\s+/g, " "));
    assert.ok(looks.every((look) => look === looks[0]) && !box().contains(document.activeElement), looks.join(" | "));
    // a text begun from it; a second click where Edit and send was is on Cancel, and nothing unchanged is sent
    const spot = button(box(), "worker-edit").getBoundingClientRect();
    button(box(), "worker-edit").click();
    await settle();
    const under = document.elementFromPoint(spot.left + 6, (button(box(), "worker-edit-cancel").getBoundingClientRect().top + 8));
    assert.ok(button(box(), "worker-edit-cancel").contains(under), under && under.outerHTML);
    assert.ok(button(box(), "worker-send-edit").disabled);
    button(box(), "worker-send-edit").click();
    await settle();
    assert.equal(made("taskAnswer").length, 0);
    const area = $("[data-assist-worker-text] textarea, textarea[data-assist-worker-text]", box());
    assert.equal(area.value, ANSWER.text);
    area.value = "Three";
    area.dispatchEvent(new Event("input", { bubbles: true }));
    await settle();
    // what is typed stays while the conversation is read again, and while another pane is open
    await assist.load("C0");
    await settle();
    assist.state.pane = "history";
    await settle();
    assert.ok(!box());
    assist.state.pane = "chat";
    await settle();
    assert.equal($("[data-assist-worker-text] textarea, textarea[data-assist-worker-text]", box()).value, "Three");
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
    await until(() => s.error && !box());
    assert.equal(s.error, "this was decided already");
    assert.ok(!box() && /You sent its answer/.test(said(worker("3"))));
    // asked again, with what was taken out; from a text of theirs; and with nowhere known to send it, it is only told as done
    await open([task("3", { state: "completed", answer: Object.assign({}, ANSWER, { hidden: 16, again: true, yours: "Four" }) })]);
    assert.equal(said($("[data-assist-worker-hidden]", box())), "16 hidden characters were taken out of it.");
    assert.ok(/Dev Assist runs on another model now, so nothing was sent/.test(said(box())) && /keeps to that provider/.test(said(box())));
    button(box(), "worker-edit").click();
    await settle();
    assert.equal($("[data-assist-worker-text] textarea, textarea[data-assist-worker-text]", box()).value, "Four");
    button(box(), "worker-edit-cancel").click();
    await open([task("3", { state: "completed", answer: Object.assign({}, ANSWER, { to: null }) })]);
    assert.deepEqual(["worker-send", "worker-edit", "worker-done"].map((action) => button(box(), action).disabled), [true, true, false]);
    const says = (to) => assist.workers.goesTo({ to }, assist.namedLabels());
    assert.ok(/which is on this site now/.test(says(Object.assign({}, TO, { local: true }))));
    assert.equal(says(null), "Where it would go could not be read now.");
});

test("a worker's thread is read in place with a way back to its card, and a link opens a conversation at one card", async () => {
    await open(THREE);
    const child = { conversation: { conversationId: "C3", title: "Task 3", agentId: "explore", openedFrom: { conversationId: "C0", title: "The move", taskId: "3", taskTitle: "Task 3" } }, items: [], tasks: [], pending: {} };
    answers.conversation = (params) => (params.conversationId === "C3" ? child : conversation(THREE));
    button(worker("3"), "worker-open").click();
    const back = () => button(document, "worker-back");
    await until(() => back() && document.activeElement === back());
    assert.ok(document.activeElement === back());
    assert.ok(!$("#m-assist-composer") && said($("#m-assist-worker-bar")).startsWith("You read the thread of a worker: Task 3"));
    button(document, "worker-back").click();
    await until(() => worker("3") && document.activeElement === worker("3"));
    assert.ok($("#m-assist-composer") && document.activeElement === worker("3"));
    assert.deepEqual(assist.workers.linkOf("/qapps?assist=C0&assistTask=3"), { conversationId: "C0", taskId: "3" });
    assert.equal(assist.workers.linkOf("/qapps/tools?x=1"), null);
    // through the click of the reminder's notification, over the page the user is on
    moqui.webrootVue = { linkBasePath: "/qapps", setUrl: (url) => calls.push({ name: "setUrl", url }) };
    assist.newConversation();
    calls = [];
    moqui.linkNotifyAction("/qapps?assist=C0&assistTask=3").handler();
    await until(() => s.convo.conversationId === "C0" && worker("3") && document.activeElement === worker("3"));
    assert.ok(!made("setUrl").length && s.convo.conversationId === "C0" && document.activeElement === worker("3"));
    moqui.openLink("/qapps/tools?assist=C0");
    assert.deepEqual(made("setUrl"), [{ name: "setUrl", url: "/qapps/tools?assist=C0" }]);
    const link = options.methods.getLinkPath.bind({ appRootPath: "", linkBasePath: "/qapps" });
    assert.deepEqual([link("/qapps?assist=C0&assistTask=3"), link("/apps#a/b"), link("/apps/x/y?z=/1")], ["/qapps?assist=C0&assistTask=3", "/qapps#a/b", "/qapps/x/y?z=/1"]);
    // another user's, or one that is gone: the server's refusal, and nothing of it
    assist.newConversation();
    answers.conversation = () => Promise.reject({ status: 404, errors: "there is no conversation C0" });
    await assist.workers.openAt("C0", "3");
    await settle();
    assert.equal(s.error, "there is no conversation C0");
    assert.ok(!worker("3") && !s.convo.conversationId);
});

test("the header has room for the agent's name: the page's actions, and at a phone's width the history, are in its menu", async () => {
    s.prompts.pageActions = [{ source: "p", screen: "/a", label: "Design this page", icon: "sym_o_draw" }, { source: "p", screen: "/b", label: "Add to a dashboard", icon: "sym_o_add" }];
    s.bootstrap = { agents: [{ agentId: "dev", name: "Dev Assist", tiers: ["fast", "balanced"] }, { agentId: "assist", name: "Assist" }], features: {} };
    await open(THREE, { context: { usedTokens: 2000, windowTokens: 200000, percent: 2 } });
    const body = $(".m-assist-body"), header = $(".m-assist-header");
    const at = async (width) => {
        body.style.setProperty("width", width + "px", "important");
        await new Promise((resolve) => setTimeout(resolve, 60));
        await settle();
        const close = $("#m-assist-close").getBoundingClientRect(), name = $(".m-assist-agent", header).getBoundingClientRect();
        assert.ok(header.scrollWidth <= header.clientWidth && close.right <= body.getBoundingClientRect().right && name.width >= 70, width + ": " + header.scrollWidth + " of " + header.clientWidth + ", name " + name.width);
        return !!$("#m-assist-history", header);
    };
    assert.deepEqual([await at(420), await at(360)], [true, false]);
    assert.ok(!$("[data-assist-page-action]", header));
    $("#m-assist-menu").click();
    await until(() => $(".q-menu #m-assist-history"));
    assert.deepEqual(Array.from(document.querySelectorAll(".q-menu [data-assist-page-action]")).map((item) => item.lastElementChild.textContent.trim()), ["Design this page", "Add to a dashboard"]);
    assert.ok($(".q-menu #m-assist-history"));
    // The page header uses the margins for buttons below 700px so Assist stays whole.
    const frame = document.createElement("iframe");
    frame.style.border = "0";
    document.body.appendChild(frame);
    const inner = frame.contentDocument;
    inner.body.innerHTML = '<div id="top"><div class="q-toolbar"><hr class="m-header-divider"></div></div>';
    for (const href of ["/libs/quasar/quasar.prod.css", "/css/WebrootVue.qvt.css"]) {
        await new Promise((resolve) => { const link = inner.createElement("link"); link.rel = "stylesheet"; link.href = href; link.onload = resolve; inner.head.appendChild(link); });
    }
    const looks = (width) => { frame.style.width = width + "px"; const of = (selector) => frame.contentWindow.getComputedStyle(inner.querySelector(selector)); return [of(".q-toolbar").paddingRight, of(".m-header-divider").display === "none"]; };
    assert.deepEqual([looks(360), looks(500), looks(699), looks(700)], [["4px", true], ["4px", true], ["4px", true], ["12px", false]]);
    frame.remove();
});

test("an approval says how many hidden characters are in it, and a plan is edited as it is and not with the marks", async () => {
    const hidden = { count: 2, names: "U+202E right-to-left override, U+200B zero width space" };
    const card = (more) => Object.assign({ approvalId: "A1", runId: "R1", status: "pending", summary: "Send <U+202E>it", hidden }, more);
    const shown = () => $('[data-approval-id="A1"]');
    await open([], { pending: { approvals: [card({ targetKind: "service", changes: [{ field: "text", label: "text", current: "", proposed: "a<U+200B>b" }] })] } });
    assert.equal(said($("[data-assist-hidden]", shown())), "2 hidden characters in this: " + hidden.names);
    assert.ok(/Send <U\+202E>it/.test(said(shown())) && /a<U\+200B>b/.test(said(shown())));
    await open([], { pending: { approvals: [card({ hidden: { count: 1, names: "x" } })] } });
    assert.equal(said($("[data-assist-hidden]", shown())), "1 hidden character in this: x");
    // the form gets the value as it is, and the card of the hand-off shows the marks
    await open([], { pending: { handoffs: [{ handoffId: "H1", status: "watching", form: "F", hidden, values: [{ field: "a", label: "a", value: "b\u200bc", shown: "b<U+200B>c" }, { field: "d", label: "d", value: "e" }] }] } });
    assert.ok(/a: b<U\+200B>c/.test(said($("#m-assist-handoff"))) && /d: e/.test(said($("#m-assist-handoff"))));
    assert.ok(/^2 hidden/.test(said($("[data-assist-hidden]", $("#m-assist-handoff")))));
    await open([], { pending: { approvals: [card({ hidden: null })] } });
    assert.ok(!$("[data-assist-hidden]", shown()));
});
