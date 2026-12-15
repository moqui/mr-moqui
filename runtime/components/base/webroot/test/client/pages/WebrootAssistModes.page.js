/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
// The modes of Assist and the plan's card in the mounted drawer (js/WebrootAssistModes.js, docs/ai/Assist.md "Modes"): the
// chip, its keys and commands, when the server is told, the card's decisions and states, and what Plan says of a step.
"use strict";
const assist = moqui.assist;
const modes = assist.modes;
const qvt = moqui.qvt;
const s = assist.state;

// the calls made, each answered by the test's own answers (a function of its parameters), else {}
let calls = [];
let answers = {};
assist.call = (name, params) => {
    calls.push(Object.assign({ name }, params));
    return Promise.resolve().then(() => (answers[name] ? answers[name](params) : {}));
};
const made = (name) => calls.filter((call) => call.name === name);

const options = qvt.rootOptions({ basePath: "/apps", linkBasePath: "/qapps", appRootPath: "" });
const host = document.createElement("div");
document.body.appendChild(host);
const app = Vue.createApp({ data: options.data, computed: options.computed, methods: options.methods, provide: options.provide,
    template: '<q-layout view="hHh LpR fFf"><q-header><div style="height:50px"></div></q-header><m-shell-assist></m-shell-assist><q-page-container><q-page></q-page></q-page-container></q-layout>' });
app.use(Quasar);
Object.keys(qvt.components).forEach((name) => app.component(name, qvt.components[name]));
app.config.globalProperties.moqui = moqui;
assist.vm = app.mount(host);
assist.clientId = "tab-a";
assist.ensureStream = () => {};
s.off = { prompts: true };
s.available = true;

const settle = async () => {
    for (let i = 0; i < 5; i++) { await Vue.nextTick(); await new Promise((resolve) => setTimeout(resolve, 0)); }
};
const $ = (selector) => document.querySelector(selector);
const input = () => $("#m-assist-composer textarea");
const tab = (el, init) => {
    const event = new KeyboardEvent("keydown", Object.assign({ key: "Tab", shiftKey: true, bubbles: true, cancelable: true }, init));
    el.dispatchEvent(event);
    return event.defaultPrevented;
};
const DEV = { agentId: "dev", name: "Dev Assist", startPath: "/apps/dev", modes: ["manual", "plan"] };
const ASSIST = { agentId: "assist", name: "Assist", startPath: "/apps", modes: ["manual", "plan"] };
// a fresh drawer with `agents`, the first picked
const open = async (...agents) => {
    calls = [];
    answers = {};
    s.bootstrap = { agents, features: {} };
    s.agentId = agents[0].agentId;
    s.draft = "";
    s.error = "";
    assist.newConversation();
    assist.openDrawer();
    await settle();
};
const CARD = { title: "Order dates", summary: "Each order has a due date.", steps: ["Add the field `dueDate`", "Show it on the order", "Test it"], artifactId: "A1",
    text: "# Order dates\n\nThe whole plan.", file: "component://my-site/plans/assist/Order-Dates.md", next: ["manual"] };
const step = (id, name, more) => Object.assign({ part: 1, kind: "tool-call", toolCallId: id, name, title: name + " line", arguments: "{}", status: "AgtcDone" }, more);
// a conversation read from the server: its calls in one message, their results, the cards that wait, and its plan
const read = (agentId, given) => assist.snapshot(s.convo, {
    conversation: { conversationId: "C1", agentId, mode: given.mode || "plan", modes: ["manual", "plan"] },
    activeRun: given.run === null ? null : Object.assign({ runId: "R1", state: "TASK_STATE_WORKING", lastEventSeq: 10, mode: given.mode || "plan" }, given.run), runs: [],
    items: [{ messageId: "M1", seq: 1, role: "assistant", runId: "R1", parts: given.steps || [step("T1", "present_plan")] },
        { messageId: "M2", seq: 2, role: "tool", runId: "R1", parts: (given.results || []).map((one) => Object.assign({ kind: "tool-result" }, one)) }],
    pending: { approvals: given.approvals || [] }, plan: given.plan === undefined ? null : given.plan }, { clientId: "tab-a" });
const waiting = (plan) => ({ approvalId: "P1", runId: "R1", toolCallId: "T1", targetKind: "plan", targetName: "plan A1", summary: "Plan: Order dates", status: "pending", plan: Object.assign({}, CARD, plan) });
const decided = (id, call, status) => ({ approvalId: id, runId: "R1", toolCallId: call, targetKind: "plan", targetName: "plan A1", summary: "Plan: Order dates", status });
const card = (id) => $('[data-approval-id="' + (id || "P1") + '"]');
const labels = (el, selector) => Array.from(el.querySelectorAll(selector)).map((one) => one.textContent.replace(/\s+/g, " ").trim());
const button = (el, action) => el.querySelector('[data-assist-action="' + action + '"]');
const type = async (selector, text) => { const el = $(selector); el.value = text; el.dispatchEvent(new Event("input", { bubbles: true })); await settle(); };

test("the chip: the mode by name and icon, Shift+Tab in the composer goes to the next and says so; Tab and every other place are untouched", async () => {
    await open(ASSIST);
    assert.equal($("#m-assist-mode").dataset.mode, "manual");
    assert.equal(tab(input()), true);
    await settle();
    assert.equal($("#m-assist-mode").dataset.mode, "plan");
    const chip = button($("#m-assist-mode"), "mode-next");
    assert.equal(chip.querySelector(".q-icon").textContent, "map");
    assert.ok(chip.textContent.indexOf("Plan first") >= 0, chip.textContent);
    assert.ok(chip.getAttribute("aria-label").indexOf("changes nothing until you approve") > 0 && chip.getAttribute("aria-label").indexOf("Shift+Tab") > 0, chip.getAttribute("aria-label"));
    assert.ok($(".m-assist-announce").textContent.indexOf("Plan first") >= 0);
    assert.equal(tab(input(), { shiftKey: false }), false, "Tab leaves the composer");
    assert.equal(tab($("#m-assist-send")), false, "elsewhere Shift+Tab moves back");
    assert.equal(s.convo.mode, "plan");
    chip.click();
    await settle();
    assert.equal(s.convo.mode, "manual", "a click goes on to the next too");
    assert.equal(made("mode").length, 0, "no conversation yet, so nothing to tell");
});

test("with the commands or the mentions listed Shift+Tab is the browser's", async () => {
    await open(ASSIST);
    s.draft = "/pl";
    await settle();
    assert.equal(tab(input()), false);
    assert.equal(modes.key({ key: "Tab", shiftKey: true, preventDefault() {} }, true), false);
    assert.equal(s.convo.mode, "manual");
});

test("an agent with no modes has no chip, its keys are the browser's and /plan says why; Auto-approve only when the server lists it", async () => {
    await open({ agentId: "shop", name: "Shop", modes: [] });
    assert.equal($("#m-assist-mode"), null);
    assert.equal(tab(input()), false);
    await assist.send("/plan");
    assert.equal(made("turn").length, 0);
    assert.ok(s.convo.notes[0].text.indexOf("no modes") > 0, s.convo.notes[0].text);
    await open(DEV);
    assert.equal(modes.label("plan"), "Plan");
    assert.deepEqual(assist.parseCommand("/mode auto"), { name: "mode", arg: "", error: "manual|plan" });
    await open(Object.assign({}, DEV, { modes: ["manual", "plan", "auto"] }));
    assert.deepEqual(assist.parseCommand("/mode Auto"), { name: "mode", arg: "auto" });
});

test("a mode chosen before the first message goes with it; /plan with a text is one turn; a new conversation is Manual", async () => {
    await open(ASSIST);
    answers.turn = () => ({ conversationId: "C9", runId: "R9", state: "TASK_STATE_SUBMITTED", queued: false });
    await assist.send("/mode plan");
    await assist.send("Close July");
    assert.deepEqual(made("turn").map((turn) => [turn.text, turn.mode]), [["Close July", "plan"]]);
    await assist.send("And August");
    assert.equal(made("turn")[1].mode, undefined, "the conversation has it now");
    assist.newConversation();
    assert.equal(s.convo.mode, "manual");
    await assist.send("/plan Close July");
    assert.deepEqual([made("turn")[2].text, made("turn")[2].mode], ["Close July", "plan"]);
    assert.equal(made("mode").length, 0);
});

test("a first message that failed is sent again with its mode", async () => {
    await open(ASSIST);
    answers.turn = () => Promise.reject({ status: 0, errors: "network" });
    await assist.send("/plan Close July");
    const id = s.convo.items[0].clientMessageId;
    answers.turn = () => ({ conversationId: "C9", runId: "R9", state: "TASK_STATE_SUBMITTED" });
    await assist.resend(id);
    assert.deepEqual(made("turn").map((turn) => turn.mode), ["plan", "plan"]);
});

test("a change in a conversation is told one at a time, the latest last, and a refusal puts the server's back", async () => {
    await open(DEV);
    read("dev", { mode: "manual" });
    answers.mode = (params) => ({ mode: params.mode });
    modes.next();
    modes.next();
    modes.next();
    await settle();
    assert.deepEqual(made("mode").map((call) => call.mode), ["plan"], "back to what was told: nothing more to tell");
    assert.equal(s.convo.mode, "plan");
    answers.mode = () => Promise.reject({ status: 400, errors: "no such mode" });
    modes.next();
    await settle();
    assert.equal(s.convo.mode, "plan");
    assert.equal(s.error, "no such mode");
});

test("while a run works a change waits for its next step, which says when; an event a reload replays changes nothing", async () => {
    await open(DEV);
    read("dev", { mode: "manual" });
    answers.mode = (params) => ({ mode: params.mode });
    modes.next();
    await settle();
    assert.equal($("[data-assist-mode-waits]").textContent, "from the next step");
    for (let seq = 1; seq <= 10; seq++) assist.apply(s.convo, "R1", { seq, type: seq === 5 ? "mode.changed" : "compaction", payload: { mode: "manual" } }, assist.ctx());
    assert.equal(s.convo.mode, "plan");
    assist.apply(s.convo, "R1", { seq: 11, type: "mode.changed", payload: { conversationId: "C1", mode: "plan" } }, assist.ctx());
    await settle();
    assert.equal($("[data-assist-mode-waits]"), null);
});

test("the plan's card: its text once, what was tried, a button for each mode the server offers, and the decision with it", async () => {
    await open(DEV);
    read("dev", { approvals: [waiting({ next: ["manual", "auto"] })], steps: [step("T0", "run_specs", { title: "run_specs · my-site" }), step("T1", "present_plan")],
        results: [{ toolCallId: "T0", name: "run_specs", isError: false, text: "", brief: "32 passed" }] });
    await settle();
    const el = card();
    assert.equal(el.querySelectorAll('[data-assist-action="preview"]').length, 0, "the kind's own buttons only");
    assert.deepEqual(labels(el, '[data-assist-action="approve"]'), ["Approve, ask for each change", "Approve, auto-approve"]);
    assert.ok(el.querySelector("[data-assist-plan-tried]").textContent.indexOf("run_specs · my-site (32 passed)") > 0);
    assert.deepEqual(labels(el, "[data-assist-plan-steps] li"), ["1.Add the field dueDate", "2.Show it on the order", "3.Test it"]);
    assert.equal(el.querySelector("[data-assist-plan-file]").getAttribute("href"), "/qapps/dev/Workspace?file=" + encodeURIComponent(CARD.file));
    answers.decide = () => ({ status: "approved" });
    button(el, "approve").click();
    await settle();
    assert.deepEqual(made("decide"), [{ name: "decide", approvalId: "P1", decision: "approve", mode: "manual" }]);
});

test("for Assist: its own words, no file, nothing tried said so, and Keep planning sends what should change", async () => {
    await open(ASSIST);
    read("assist", { approvals: [waiting({ file: null })] });
    await settle();
    assert.deepEqual(labels(card(), '[data-assist-action="approve"]'), ["Approve, show me each step"]);
    assert.equal(button(card(), "plan-edit"), null);
    assert.equal(card().querySelector("[data-assist-plan-tried]").textContent, "Nothing was tried first");
    button(card(), "reject").click();
    await settle();
    await type("[data-assist-feedback]", "Leave August out");
    button(card(), "reject-send").click();
    await settle();
    assert.deepEqual(made("decide"), [{ name: "decide", approvalId: "P1", decision: "reject", feedback: "Leave August out" }]);
});

test("a plan in a file is approved as edited, whole", async () => {
    await open(DEV);
    read("dev", { approvals: [waiting()] });
    await settle();
    button(card(), "plan-edit").click();
    await settle();
    await type('[data-assist-plan-edit="text"]', "# Order dates\n\nMine.");
    await type('[data-assist-plan-edit="steps"]', "One\n\n Two ");
    answers.decide = () => Promise.reject({ status: 400, errors: "A plan has steps" });
    button(card(), "approve").click();
    await settle();
    assert.equal(card().querySelector("[data-assist-plan-error]").textContent, "A plan has steps");
    assert.ok(card().querySelector('[data-assist-plan-edit="text"]'), "refused, it stays open with the edits");
    assert.deepEqual(made("decide")[0].arguments, { title: CARD.title, summary: CARD.summary, steps: ["One", "Two"], text: "# Order dates\n\nMine.", file: CARD.file });
});

test("an approved plan shows its steps as they are done, on its card and by the composer, then that it is complete", async () => {
    await open(DEV);
    read("dev", { approvals: [waiting()] });
    s.convo.seq.R1 = 10;
    const send = (seq, type, payload) => assist.apply(s.convo, "R1", { seq, type, payload }, assist.ctx());
    send(11, "approval.decided", { approvalId: "P1", toolCallId: "T1", decision: "approve", status: "approved", mode: "manual" });
    assert.equal(s.convo.mode, "manual", "approving a plan ends Plan");
    const steps = (done) => CARD.steps.map((text, at) => ({ text, done: at < done }));
    send(12, "plan.update", { artifactId: "A1", version: 1, title: CARD.title, status: "approved", steps: steps(1), file: CARD.file });
    await settle();
    assert.equal(card().querySelector("[data-assist-card-status]").textContent, "Approved");
    assert.deepEqual(Array.from(card().querySelectorAll("li")).map((li) => li.dataset.done), ["true", "false", "false"]);
    assert.ok(button($("#m-assist-mode"), "plan-progress").textContent.indexOf("1 of 3 steps done") > 0);
    assert.equal(button(card(), "approve"), null);
    send(13, "plan.update", { artifactId: "A1", version: 1, title: CARD.title, status: "done", steps: steps(3), file: CARD.file });
    await settle();
    assert.equal(card().querySelector("[data-assist-card-status]").textContent, "Completed");
    assert.equal(button($("#m-assist-mode"), "plan-progress"), null);
});

test("read again: a plan replaced by a newer one says so, and one whose time ran out can be gone on with", async () => {
    await open(DEV);
    const stored = Object.assign({}, CARD, { status: "expired", steps: CARD.steps.map((text) => ({ text, done: false })) });
    read("dev", { run: null, plan: stored, steps: [step("T1", "present_plan", { approvalId: "P1", approval: decided("P1", "T1", "rejected") }),
        step("T2", "present_plan", { approvalId: "P2", approval: decided("P2", "T2", "expired") })] });
    await settle();
    assert.equal(card("P1").querySelector("[data-assist-plan]").dataset.state, "superseded");
    assert.equal(card("P1").querySelector("[data-assist-card-status]").textContent, "Replaced by a newer plan");
    assert.equal(card("P2").querySelector("[data-assist-plan]").dataset.state, "expired");
    assert.equal(card("P2").querySelector("[data-assist-plan-text]"), null, "its text folded");
    button(card("P2"), "plan-go-on").click();
    assert.equal(made("turn")[0].text, "Go on with the plan");
    // another plan that replaces it says so of the one before, which then has nothing to press
    s.convo.seq.R1 = 10;
    const send = (seq, plan) => assist.apply(s.convo, "R1", { seq, type: "plan.update", payload: plan }, assist.ctx());
    send(11, { artifactId: "A1", title: CARD.title, status: "superseded", steps: stored.steps });
    send(12, { artifactId: "A2", title: "Another", status: "presented", steps: [] });
    await settle();
    assert.equal(card("P2").querySelector("[data-assist-plan]").dataset.state, "superseded");
    assert.equal(button(card("P2"), "plan-go-on"), null);
    assert.equal(s.convo.plan.artifactId, "A2");
});

test("a write Plan refused says so and is no failure; a plan file it wrote opens from its step, with no card", async () => {
    const steps = [step("T3", "propose_edit"), step("T4", "propose_edit", { approval: { approvalId: "P4", runId: "R1", toolCallId: "T4", targetKind: "file", targetName: CARD.file, status: "executed", decisionChannel: "mode" } })];
    const results = [{ toolCallId: "T3", name: "propose_edit", isError: true, text: '{"error":"plan_mode","instruction":"Plan mode is on"}' },
        { toolCallId: "T4", name: "propose_edit", isError: false, text: "Written: " + CARD.file + ". Present the plan with present_plan and its file." }];
    await open(DEV);
    read("dev", { steps, results });
    await settle();
    const rows = document.querySelectorAll('[data-assist-item="step"]');
    assert.equal(rows[0].dataset.status, "denied");
    assert.ok(rows[0].querySelector("[data-assist-plan-refused]").textContent.indexOf("Plan is on") > 0);
    assert.equal(rows[0].querySelector(".text-negative"), null);
    assert.equal(rows[1].querySelector("a").textContent, "descriptionplans/assist/Order-Dates.md");
    assert.equal(document.querySelectorAll('[data-assist-card="approval"]').length, 0);
    // a user with no agent of Dev AIDE reads its name
    await open(ASSIST);
    read("assist", { steps, results });
    await settle();
    assert.equal(document.querySelector('[data-assist-plan-file]').tagName, "SPAN");
});
