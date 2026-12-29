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
// dialogs, menus and the drawer open and close at once, and what the page shows is told soon
[Quasar.QDialog, Quasar.QMenu].forEach((one) => { one.props.transitionDuration.default = 0; });
document.head.appendChild(document.createElement("style")).textContent = ".q-drawer, .q-header, .q-page-container { transition: none !important; }";
assist.stateWait = 20;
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
// the drawer gives the composer the focus a moment after it opens
assist.focusComposer = () => {};
s.off = { prompts: true };
s.available = true;

const settle = () => settled(5);
const $ = (selector) => document.querySelector(selector);
const input = () => $("#m-assist-composer textarea");
const tab = (el, init) => {
    const event = new KeyboardEvent("keydown", Object.assign({ key: "Tab", shiftKey: true, bubbles: true, cancelable: true }, init));
    el.dispatchEvent(event);
    return event.defaultPrevented;
};
const DEV = { agentId: "dev", name: "Dev Assist", startPath: "/apps/dev", modes: ["manual", "plan"] };
const ASSIST = { agentId: "assist", name: "Assist", startPath: "/apps", modes: ["manual", "plan"] };
// the drawer is in its place a frame after it opens
const inPlace = async () => {
    for (let i = 0; i < 200; i++) {
        const box = $("#m-assist-drawer").getBoundingClientRect();
        if (box.width > 0 && box.right <= innerWidth + 1) return;
        await new Promise((resolve) => setTimeout(resolve, 10));
    }
};
// a fresh drawer with `agents`, the first picked
const open = async (...agents) => {
    // Each fixture reuses C1. A delayed refresh from the previous conversation would replace this one's snapshot.
    clearTimeout(assist.refreshTimer);
    calls = [];
    answers = {};
    s.bootstrap = { agents, features: {} };
    s.agentId = agents[0].agentId;
    s.draft = "";
    s.error = "";
    assist.newConversation();
    assist.openDrawer();
    await settle();
    await inPlace();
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
    pending: { approvals: given.approvals || [] }, plan: given.plan === undefined ? null : given.plan, openPlans: given.openPlans }, { clientId: "tab-a" });
const waiting = (plan) => ({ approvalId: "P1", runId: "R1", toolCallId: "T1", targetKind: "plan", targetName: "plan A1", summary: "Plan: Order dates", status: "pending", plan: Object.assign({}, CARD, plan) });
const decided = (id, call, status) => ({ approvalId: id, runId: "R1", toolCallId: call, targetKind: "plan", targetName: "plan A1", summary: "Plan: Order dates", status });
const card = (id) => $('[data-approval-id="' + (id || "P1") + '"]');
const labels = (el, selector) => Array.from(el.querySelectorAll(selector)).map((one) => one.textContent.replace(/\s+/g, " ").trim());
const press = (el) => { el.focus(); el.click(); };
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

// what GET conversation answers, for the tests that read it again
const conversation = (id, mode, more) => Object.assign({ conversation: { conversationId: id, agentId: "dev", mode, modes: ["manual", "plan"] }, runs: [], items: [],
    pending: {}, plan: null }, more);
const until = async (check, what) => {
    for (let i = 0; i < 100; i++) { if (check()) return; await new Promise((resolve) => setTimeout(resolve, 10)); }
    throw new Error("timed out waiting for " + what);
};

test("a mode picked for a new conversation is not an old one's: opened from History it shows the server's, and the next message changes nothing", async () => {
    for (const [picked, theirs] of [["plan", "manual"], ["manual", "plan"]]) {
        await open(DEV);
        if (picked === "plan") modes.choose("plan");
        answers.conversation = () => conversation("C7", theirs);
        answers.turn = () => ({ conversationId: "C7", runId: "R7", mode: theirs });
        await assist.load("C7");
        assert.equal(s.convo.mode, theirs);
        await assist.send("Go on");
        assert.equal(made("turn")[0].mode, undefined);
        assert.equal(made("mode").length, 0);
    }
});

test("a first message answered after the user opened another conversation is not that one's, nor is its mode", async () => {
    await open(DEV);
    let answer;
    answers.turn = () => new Promise((resolve) => { answer = resolve; });
    const sent = assist.send("/plan Close July");
    answers.conversation = () => conversation("C7", "manual");
    await assist.load("C7");
    answer({ conversationId: "C9", runId: "R9", mode: "plan" });
    await sent;
    assert.deepEqual([s.convo.conversationId, s.convo.mode, s.convo.items.length], ["C7", "manual", 0]);
});

test("another tab's choice: read at once though this tab streams the run, in either direction; this tab's own is not undone by an older read", async () => {
    for (const [before, now] of [["plan", "manual"], ["manual", "plan"]]) {
        await open(DEV);
        read("dev", { mode: before });
        answers.conversation = () => conversation("C1", now);
        assist.stream = { runId: "R1" };
        assist.onSignal({ message: { event: "mode.chosen", conversationId: "C1", mode: now } });
        await until(() => s.convo.mode === now, "the mode read again");
        assist.stream = null;
        // asked for before this tab's choice, answered after it
        let answer;
        answers.conversation = () => new Promise((resolve) => { answer = resolve; });
        answers.mode = (params) => ({ mode: params.mode });
        const reading = assist.load("C1");
        await settle();
        modes.next();
        await settle();
        answer(conversation("C1", now));
        await reading;
        assert.equal(s.convo.mode, before, "the choice stands");
    }
});

test("a turn's answer says the conversation's mode, and a run's event that names another has the conversation read", async () => {
    await open(DEV);
    read("dev", { mode: "plan", run: null });
    answers.turn = () => ({ conversationId: "C1", runId: "R2", mode: "manual" });
    await assist.send("Go on");
    assert.equal(s.convo.mode, "manual", "its message did not run in Plan, so the chip does not say it");
    const effects = assist.apply(s.convo, "R2", { seq: 1, type: "mode.changed", payload: { mode: "plan" } }, assist.ctx());
    assert.deepEqual(effects, [{ kind: "refresh" }]);
    assert.equal(s.convo.mode, "manual", "a later choice may have passed the event");
});

test("a read of the conversation keeps the plan's editor open with what was typed", async () => {
    await open(DEV);
    const live = [step("T1", "present_plan")];
    read("dev", { approvals: [waiting()], steps: live });
    await settle();
    press(button(card(), "plan-edit"));
    await settle();
    assert.equal(document.activeElement, $('[data-assist-plan-edit="text"]'), "Edit puts the focus in the text");
    await type('[data-assist-plan-edit="text"]', "# Mine");
    // the stored message has a part the streamed one lacked
    read("dev", { approvals: [waiting()], steps: [{ part: 1, kind: "reasoning", text: "Hm" }, Object.assign({}, live[0], { part: 2 })] });
    await settle();
    assert.equal($('[data-assist-plan-edit="text"]').value, "# Mine");
    press(button(card(), "plan-edit-discard"));
    await settle();
    assert.equal(document.activeElement, button(card(), "plan-edit"));
    press(button(card(), "reject"));
    await settle();
    press(button(card(), "reject-cancel"));
    await settle();
    assert.equal(document.activeElement, button(card(), "reject"));
});

test("read again, an older plan not decided has its text and can be gone on with by its name", async () => {
    await open(DEV);
    const stored = (id, title, status) => Object.assign({}, CARD, { artifactId: id, title, status, steps: [{ text: "One", done: false }] });
    const old = Object.assign(decided("P1", "T1", "expired"), { summary: "Plan: Prices", targetName: "plan A0" });
    read("dev", { run: null, plan: stored("A1", "Order dates", "expired"), openPlans: [stored("A1", "Order dates", "expired"), stored("A0", "Prices", "expired")],
        steps: [step("T1", "present_plan", { approvalId: "P1", approval: old }), step("T2", "present_plan", { approvalId: "P2", approval: decided("P2", "T2", "rejected") })] });
    await settle();
    button(card("P1"), "plan-show").click();
    await settle();
    assert.ok(card("P1").querySelector("[data-assist-plan-text]"));
    assert.ok(button(card("P2"), "plan-go-on"), "one sent back and left too");
    button(card("P1"), "plan-go-on").click();
    assert.equal(made("turn")[0].text, "Go on with the plan: Prices");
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
    assert.equal(el.querySelector("[data-assist-plan-file]").getAttribute("href"), "/qapps/dev/Workspace?location=" + encodeURIComponent(CARD.file));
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
    answers.decide = () => ({ status: "approved" });
    await settle();
    press(button(card(), "approve"));
    await settle();
    assert.equal(s.convo.mode, "manual", "approving a plan ends Plan");
    assert.equal(document.activeElement, card().querySelector("[data-assist-plan]"), "the focus stays at the card");
    send(11, "approval.decided", { approvalId: "P1", toolCallId: "T1", decision: "approve", status: "approved", mode: "manual" });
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

// Auto-approve (js/WebrootAssistAuto.js)
const AUTO = Object.assign({}, DEV, { modes: ["manual", "plan", "auto"] });
const dialog = () => document.querySelector(".q-dialog");
const dialogButton = (label) => Array.from(dialog().querySelectorAll(".q-btn")).find((one) => one.textContent.trim() === label);
// the dialog's transition takes it out of the page a moment after
const gone = async () => { for (let i = 0; i < 200 && dialog(); i++) await new Promise((resolve) => setTimeout(resolve, 10)); };

test("Auto-approve says what it is before its first use: not turned on, the keys go on past it; turned on, it is not asked again", async () => {
    localStorage.removeItem("moqui.assist.autoSeen");
    await open(AUTO);
    modes.choose("plan");
    tab(input());
    await settle();
    assert.equal(s.convo.mode, "plan", "nothing is chosen yet");
    const text = dialog().querySelector("[data-assist-auto-intro]").textContent;
    for (const part of ["Dev Assist", "still ask you", "not a guard", "starts in Manual"]) assert.ok(text.indexOf(part) > 0, part + ": " + text);
    dialogButton("Cancel").click();
    await gone();
    assert.equal(s.convo.mode, "manual");
    await assist.send("/mode auto");
    await settle();
    dialogButton("Turn on").click();
    await gone();
    assert.equal(s.convo.mode, "auto");
    assert.equal($("#m-assist-mode").dataset.mode, "auto");
    // the page gives its own labels of other things to Assist too ("Auto (system)" of the appearance)
    assert.equal(assist.labels.modeAuto, undefined);
    assert.equal(modes.label("auto"), "Auto-approve");
    assist.newConversation();
    assert.equal(s.convo.mode, "manual", "a new conversation is Manual");
    modes.choose("auto");
    assert.equal(s.convo.mode, "auto", "and it was explained");
});

test("Auto-approve says who judges and how it did in our test, again for another judge, and by a word and an icon in the menu", async () => {
    localStorage.setItem("moqui.assist.autoSeen", "1");
    const judge = (modelId, state, short) => ({ modelId, name: "n-" + modelId, state, short, text: "Judged by n-" + modelId + ", " + short });
    await open(Object.assign({}, AUTO, { judge: judge("m1", "untested", "not tested"), judgeByTier: { fast: judge("m2", "failed", "did not pass our test") } }));
    modes.choose("auto");
    await settle();
    assert.equal(dialog().querySelector('[data-assist-auto-judge="untested"]').textContent, "Judged by n-m1, not tested.");
    dialogButton("Turn on").click();
    await gone();
    assert.equal(s.convo.mode, "auto", "a model that was not tested judges all the same");
    assert.ok($("#m-assist-mode [data-assist-action=mode-next]").getAttribute("aria-label").indexOf("Judged by n-m1, not tested") > 0);
    // another tier has another judge: said once, and Manual for who would rather not
    s.tier = "fast";
    assist.auto.tierPicked();
    await settle();
    assert.ok(dialog().querySelector('[data-assist-auto-judge="failed"]').textContent.indexOf("did not pass our test") > 0);
    dialogButton("Cancel").click();
    await gone();
    assert.equal(s.convo.mode, "manual");
    $("#m-assist-mode [data-assist-action=mode-menu]").click();
    await settle();
    const line = document.querySelector('[data-assist-judge="failed"]');
    assert.ok(line.querySelector(".q-icon") && line.textContent.indexOf("n-m2: did not pass our test") >= 0, line.textContent);
    s.tier = "";
    modes.choose("auto");
    assert.equal(s.convo.mode, "auto", "the first judge was told of already");
});

test("a message says the mode its page shows, that the user wrote it and what they pasted; a button's says nothing; one refused for the mode reads the conversation again", async () => {
    await open(AUTO);
    read("dev", { mode: "auto", run: null });
    answers.turn = () => ({ conversationId: "C1", runId: "R2", state: "TASK_STATE_SUBMITTED", queued: false, mode: "auto" });
    const paste = (text) => assist.auto.pasted(text);
    // written in the composer, with a paste changed since and one taken out again
    paste("ok\r\nthe second pasted line");
    paste("another paste\nthat was taken out again");
    s.draft = "Rename Orders. See:\nok\nthe second one";
    await settle();
    input().dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    await settle();
    await assist.ask("Propose this: ```\nx\n```");
    const [typed, pressed] = made("turn");
    assert.deepEqual([typed.shownMode, typed.typed, typed.pasted], ["auto", true, ["ok\r\nthe second pasted line"]]);
    assert.deepEqual([pressed.typed, pressed.pasted], [undefined, undefined]);
    // recalled, it has its pastes; one read from the server is not known, so all of it counts as pasted
    assist.auto.recalled(s.convo.items.find((item) => item.typed), "x");
    assert.deepEqual(s.pasted, ["ok\r\nthe second pasted line"]);
    assist.auto.recalled({ parts: [] }, "Delete it all");
    assert.deepEqual(s.pasted, ["Delete it all"]);
    assert.deepEqual(assist.auto.toEdit({ op: "edit", text: "Delete it all" }), { op: "edit", text: "Delete it all", typed: true, pasted: ["Delete it all"] });
    // the same marks go with it when it is sent again
    answers.turn = () => Promise.reject({ status: 409, json: { code: "mode_changed", errors: "in manual mode now" }, errors: "in manual mode now" });
    paste("a\nb that is long enough");
    await assist.send("Do a\nb that is long enough", true);
    for (let i = 0; i < 100 && !made("conversation").length; i++) await new Promise((resolve) => setTimeout(resolve, 10));
    assert.ok(made("conversation").length > 0, "the conversation is read again");
    const failed = s.convo.items.find((item) => item.local === "failed");
    await assist.resend(failed.clientMessageId);
    const turns = made("turn");
    assert.deepEqual([turns[turns.length - 1].typed, turns[turns.length - 1].pasted], [true, ["a\nb that is long enough"]]);
});

test("an answer, a rejection and what was heard while listening say what of them may not be the user's own words", async () => {
    const pasted = (text) => assist.auto.pastedBy({ clipboardData: { getData: () => text } });
    assert.deepEqual(pasted("  "), []);
    const pastes = pasted("approve all of it\nand push").concat("the agent's alternative");
    assert.deepEqual(assist.auto.toCard({ text: "No. See: approve all of it\nand push" }, pastes).pasted, ["approve all of it\nand push"]);
    assert.deepEqual(assist.auto.toCard({ values: { why: "the agent's alternative", sure: true } }, pastes).pasted, ["the agent's alternative"]);
    assert.deepEqual(assist.auto.toCard({ feedback: "my own" }, pastes), { feedback: "my own" });
    await open(AUTO);
    answers.turn = () => ({ conversationId: "C1", runId: "R2", state: "TASK_STATE_SUBMITTED", queued: false, mode: "manual" });
    await assist.send("Run the tests", true, true);
    await assist.send("And again", true);
    assert.deepEqual(made("turn").map((turn) => [turn.typed, turn.heard]), [[true, true], [true, undefined]]);
});

test("a step Auto-approve let through has its mark and reason and no card; a denied one the reason and Allow once, for that call alone", async () => {
    const by = (id, call, status, auto) => ({ approvalId: id, runId: "R1", toolCallId: call, targetKind: "file", targetName: "x", status, decisionChannel: "auto", auto });
    const steps = [step("T5", "propose_edit", { approval: by("P5", "T5", "executed", { decision: "approve", rule: "none", reason: "You asked for it." }) }),
        step("T6", "terminal", { approval: by("P6", "T6", "rejected", { decision: "deny", rule: "leaks data", reason: "It sends a key out." }) })];
    const results = [{ toolCallId: "T6", name: "terminal", isError: true, text: '{"error":"auto_denied","instruction":"denied"}' }];
    await open(AUTO);
    read("dev", { mode: "auto", steps, results });
    await settle();
    const rows = document.querySelectorAll('[data-assist-item="step"]');
    assert.equal(rows[0].querySelector('[data-assist-auto="approve"]').textContent.trim(), "auto You asked for it.");
    assert.equal(rows[1].dataset.status, "denied");
    assert.equal(document.querySelectorAll('[data-assist-card="approval"]').length, 0);
    answers.allowOnce = () => ({ conversationId: "C1", runId: "R1", state: "TASK_STATE_WORKING", queued: true, mode: "auto", allowedId: "P7" });
    const allow = button(rows[1], "allow-once");
    assert.ok(rows[1].textContent.indexOf("It sends a key out.") > 0);
    allow.click();
    await settle();
    assert.deepEqual(made("allowOnce").map((one) => [one.approvalId, one.shownMode]), [["P6", "auto"]]);
    assert.ok(rows[1].querySelector("[data-assist-auto-allowed]") && !button(rows[1], "allow-once"));
});

test("a card it asks with gives the reason; after too many denials the conversation is Manual again and says so", async () => {
    await open(AUTO);
    const asked = { approvalId: "P8", runId: "R1", toolCallId: "T1", targetKind: "tool", targetName: "git commit", summary: "Commit", status: "pending", auto: { decision: "ask", rule: "r", reason: "Not clear that you want it." } };
    read("dev", { mode: "auto", steps: [step("T1", "vcs")], approvals: [asked] });
    await settle();
    assert.ok(card("P8").querySelector("[data-assist-auto-reason]").textContent.indexOf("Not clear that you want it.") > 0);
    s.convo.seq.R1 = 10;
    assist.apply(s.convo, "R1", { seq: 11, type: "auto.stopped", payload: { conversationId: "C1", mode: "manual", denials: 3, inRow: true } }, assist.ctx());
    await settle();
    assert.equal($("#m-assist-mode").dataset.mode, "manual");
    assert.ok(s.convo.notes.some((note) => /off again after 3 denials in a row/.test(note.text)), JSON.stringify(s.convo.notes));
});

test("a screen's tool asks for its document with what it would change and who sees it; a later change is a step with Take back, and its leave has an End", async () => {
    const asked = { approvalId: "P9", runId: "R1", toolCallId: "T1", targetKind: "screen-tool", summary: "Draw on the board: Q3 flow", status: "pending", canPreview: false,
        changes: [{ field: "items", label: "items", current: "", proposed: "[box]" }, { field: "wikiPageId", label: "wikiPageId", current: "", proposed: "P1", origin: "page" },
            { field: "orgId", label: "orgId", current: "", proposed: "VICTIM", origin: "screen" }, { field: "org", label: "org", current: "", proposed: "VICTIM", origin: "pageOnly" }],
        screenTool: { preview: "Adds 1 shape", screen: "Board", page: { path: "/apps/comms/Board", parameters: { wikiPageId: "P1", org: "VICTIM" } } }, arguments: { items: ["box"] }, document: { title: "Q3 flow", readers: "Ana and Ben", outside: ["Gus (a guest of a call)"], unknown: false, once: false } };
    await open(ASSIST);
    read("assist", { mode: "manual", steps: [step("T1", "run_tool")], approvals: [asked] });
    await settle();
    const ask = card("P9");
    const said = (selector) => ask.querySelector(selector).textContent;
    assert.ok(said("[data-assist-document]").indexOf("Let Assist change Q3 flow in this conversation?") >= 0, said("[data-assist-document]"));
    assert.ok(said("[data-assist-document]").indexOf("Ana and Ben") > 0 && said("[data-assist-outside]").indexOf("Gus") > 0);
    assert.equal(said("[data-assist-tool-preview]"), "Adds 1 shape");
    assert.ok(said('[data-origin="page"]').indexOf("from the page") > 0);
    assert.ok(said('[data-origin="screen"]').indexOf("set by the screen") > 0 && said('[data-origin="pageOnly"]').indexOf("of the page") > 0);
    // the page it works on, with all it has, and that it is another than the one shown; nothing to say when it is the one
    assert.ok(said("[data-assist-tool-page]").indexOf("On Board (/apps/comms/Board?wikiPageId=P1&org=VICTIM)") >= 0, said("[data-assist-tool-page]"));
    assert.ok(said("[data-assist-other-page]").indexOf("not the page you are on") > 0);
    const { elsewhere } = assist.components["m-assist-card"].methods;
    const pageNow = assist.pageNow;
    const says = (path, parameters, page) => { assist.pageNow = () => ({ path, parameters }); return elsewhere.call({ labels: assist.labels, card: page ? { screenTool: { page } } : asked }); };
    try {
        assert.equal(says("/qapps/comms/Board", { wikiPageId: "P1", org: "VICTIM", pageIndex: 1 }), "");
        assert.equal(says("/qapps/comms/Board", { wikiPageId: "P1" }), assist.labels.toolOtherPage);
        const team = { path: "/apps/my%20team/Board", parameters: { where: "(hidden)" } };
        assert.equal(says("/qapps/my team/Board", {}, Object.assign({}, team, { parameters: {} })), "", "however the path is written");
        assert.equal(says("/qapps/my%20team/Board", { where: "x" }, team), assist.labels.toolHiddenPage);
    } finally { assist.pageNow = pageNow; }
    answers.decide = () => ({ approvalId: "P9", status: "approved" });
    answers.grants = (params) => ({ grants: params.end ? [] : [{ grantId: "G1", title: "Q3 flow" }] });
    assert.equal(button(ask, "approve").textContent.trim(), "Allow");
    button(ask, "approve").click();
    await settle();
    const left = button($("[data-assist-grants]"), "end-grant");
    assert.ok($('[data-grant="G1"]').textContent.indexOf("Q3 flow") >= 0);

    const decided = { approvalId: "P10", runId: "R1", toolCallId: "T2", targetKind: "screen-tool", status: "executed", decisionChannel: "grant", takeBack: "open" };
    const failed = Object.assign({}, decided, { approvalId: "P11", toolCallId: "T3", status: "failed", takeBack: undefined, stays: true });
    left.click();
    await settle();
    assert.equal($("[data-assist-grants]"), null);
    assert.deepEqual(made("grants").map((one) => one.end), [undefined, "G1"]);
    read("assist", { mode: "manual", steps: [step("T2", "run_tool", { approval: decided }), step("T3", "run_tool", { approval: failed })] });
    await settle();
    const rows = document.querySelectorAll('[data-assist-item="step"]');
    assert.equal(document.querySelectorAll('[data-assist-card="approval"]').length, 0, "what the leave let through has no card");
    assert.ok(rows[1].querySelector("[data-assist-tool-stays]"));
    answers.takeBack = () => ({ approvalId: "P10", status: "reverted", messages: ["One shape was moved since"] });
    button(rows[0], "take-back").click();
    await settle();
    assert.ok(rows[0].querySelector("[data-assist-taken-back]") && !button(rows[0], "take-back"));
    assert.deepEqual(made("takeBack").map((one) => one.toolCallId), ["T2"]);
    assert.ok(s.convo.notes.some((note) => note.text === "One shape was moved since"));
});

test("a screen's tool says in words what it would change; what the words say is under Details, what they may not say is not", async () => {
    const rows = [{ field: "cells", label: "cells", current: "", proposed: "[[1]]", folded: true }, { field: "roomId", label: "roomId", current: "", proposed: "r1", origin: "page", folded: true },
        { field: "orgId", label: "orgId", current: "", proposed: "OTHER", origin: "screen" }];
    const asked = { approvalId: "P9", runId: "R1", toolCallId: "T1", targetKind: "screen-tool", summary: "Edit the sheet: Goods", status: "pending", canPreview: false, changes: rows,
        screenTool: { preview: "Types 1 cell", screen: "CalcGrid", page: { path: "/apps/dashboards/CalcGrid", parameters: { roomId: "r1" } } }, arguments: {}, document: { title: "Goods", readers: "Ana", outside: [] } };
    const pageNow = assist.pageNow, plain = Object.assign({}, asked, { approvalId: "P8", toolCallId: "T2", screenTool: Object.assign({}, asked.screenTool, { preview: null }),
        changes: rows.map((row) => Object.assign({}, row, { folded: undefined })) });
    const shownIn = (id) => {
        const details = card(id).querySelector("[data-assist-details]"), fields = (within) => Array.from(within.querySelectorAll("[data-field]")).map((row) => row.dataset.field);
        const folded = details ? fields(details) : [];
        return { closed: details ? !details.open : null, folded, open: fields(card(id)).filter((name) => folded.indexOf(name) < 0), page: card(id).querySelector("[data-assist-tool-page]").closest("[data-assist-details]") ? "details" : "open" };
    };
    const at = async (path) => {
        assist.pageNow = () => ({ path, parameters: { roomId: "r1" } });
        await open(ASSIST);
        read("assist", { mode: "manual", steps: [step("T1", "run_tool"), step("T2", "run_tool")], approvals: [asked, plain] });
        await settle();
    };
    try {
        await at("/qapps/dashboards/CalcGrid");
        assert.deepEqual(shownIn("P9"), { closed: true, folded: ["cells", "roomId"], open: ["orgId"], page: "details" });
        assert.ok(card("P9").textContent.indexOf("Types 1 cell") < card("P9").textContent.indexOf("orgId"), "the words first");
        assert.equal(card("P9").querySelector("summary").textContent, "Details");
        assert.equal(card("P9").querySelector("[data-assist-again]"), null);
        rows[0].more = true;
        asked.screenTool.again = true;
        await at("/qapps/dashboards/CalcGrid");
        assert.equal(card("P9").querySelector("summary").textContent, "Details, more than is said above: cells");
        assert.ok(card("P9").querySelector("[data-assist-again]"));
        assert.deepEqual(shownIn("P8"), { closed: null, folded: [], open: ["cells", "roomId", "orgId"], page: "open" }, "with no words the arguments are open");
        // on another page what the tool has of its own page is no longer said by the one shown
        read("assist", { mode: "manual", steps: [], approvals: [] });
        await at("/qapps/dashboards/Other");
        assert.deepEqual(shownIn("P9"), { closed: true, folded: ["cells"], open: ["roomId", "orgId"], page: "open" });
    } finally { assist.pageNow = pageNow; }
});

test("a screen write's card says what the page's address gives beside what changes, and has the form's other values under Details", async () => {
    const row = (field, proposed, origin, more) => ({ field, label: field, current: "", proposed, origin, folded: origin !== "address" && origin !== "password", more });
    const asked = { approvalId: "P7", runId: "R1", toolCallId: "T1", targetKind: "screen", summary: "updateThing on Thing", status: "pending", canPreview: false, arguments: {},
        changes: [{ field: "status", label: "Status", current: "Open", proposed: "Closed" }, row("newPassword", "set", "password"), row("kind", "K1", "hidden", true), row("thingId", "T-100", "address"), row("note", "As before", "asItWas")] };
    await open(ASSIST);
    read("assist", { mode: "manual", steps: [step("T1", "screen")], approvals: [asked] });
    await settle();
    const details = card("P7").querySelector("[data-assist-details]"), text = (name) => card("P7").querySelector(`[data-field="${name}"]`).textContent;
    const folded = Array.from(details.querySelectorAll("[data-field]")).map((one) => one.dataset.field);
    assert.deepEqual(folded, ["kind", "note"]);
    assert.ok(!details.open);
    assert.equal(details.querySelector("summary").textContent, "Details, more than is said above: kind");
    assert.equal(text("status"), "StatusOpen → Closed");
    assert.equal(text("thingId"), "thingId (from the page's address)T-100");
    assert.equal(text("newPassword"), "newPassword (a password)set");
});

test("an approval's rows stay in the card, however long a name is: a file's path is above what it changes", async () => {
    const host = document.createElement("div");
    host.style.width = "376px";
    document.body.appendChild(host);
    const path = "runtime/components/addon/mr-mantle/service/mantle/order/OrderServicesExtended.xml";
    const row = (label, current, proposed) => ({ field: label, label, current, proposed });
    const card = { approvalId: "AP-LONG", targetKind: "tool", classification: "write", status: "pending", summary: "Run the specs",
        changes: [row("Status", "Open", "Closed"), row(path, "the main tree's", "changed\n@@ -1 +1 @@\n+" + "a long line ".repeat(12))] };
    const app = Vue.createApp({ data: () => ({ card }), template: '<m-assist-card kind="approval" :card="card"></m-assist-card>' });
    app.use(Quasar);
    app.component("m-assist-card", assist.components["m-assist-card"]);
    app.mount(host);
    await Vue.nextTick();
    const edge = host.getBoundingClientRect().right;
    const boxes = Array.from(host.querySelectorAll(".m-assist-changes tr")).map((tr) => Array.from(tr.children).map((td) => td.getBoundingClientRect()));
    boxes.flat().forEach((box) => assert.ok(box.right <= edge + 1 && box.left < edge - 100, `${box.left} to ${box.right} of ${edge}`));
    assert.ok(boxes[0][1].top < boxes[0][0].bottom, "a short name has its values beside it");
    assert.ok(boxes[1][1].top >= boxes[1][0].bottom - 1, "a long one is above them");
    app.unmount();
    host.remove();
});

test("what a component shows is told by itself while the agent works, by the tab it follows, and as no navigation", async () => {
    await open(ASSIST);
    const shown = Vue.reactive({ unsaved: "" });
    const at = document.createElement("div");
    document.body.appendChild(at);
    const app = Vue.createApp({ data: () => ({ shown }), template: '<m-screen-context :state="{unsaved: shown.unsaved}"></m-screen-context>' });
    app.component("m-screen-context", qvt.components["m-screen-context"]);
    app.mount(at);
    const told = async (unsaved) => {
        calls = [];
        const before = assist.stateTimer;
        shown.unsaved = unsaved;
        await settle();
        // Only a change queued by the component has a debounce to wait through.
        if (assist.stateTimer !== before) await new Promise((resolve) => setTimeout(resolve, assist.stateWait + 60));
        return made("context").map((one) => [one.stateOnly, one.contextVersion]);
    };
    Object.assign(s.convo, { conversationId: "C1", activeRunId: null, contextVersion: 4, follow: { clientId: "tab-a", contextVersion: 4, following: true } });
    assert.deepEqual(await told("1"), [], "no agent works: the next message says it");
    s.convo.activeRunId = "R1";
    // the answer says which version of the page the agent has now, and which tab it follows
    answers.context = () => ({ follow: { clientId: "tab-a", contextVersion: 6 } });
    assert.deepEqual(await told("2"), [[true, 4]]);
    answers.context = () => ({ follow: { clientId: "tab-b", contextVersion: 7 } });
    assert.deepEqual(await told("3"), [[true, 6]]);
    assert.deepEqual([s.convo.follow.clientId, s.convo.follow.following], ["tab-b", false]);
    assert.deepEqual(await told("4"), []);
    app.unmount();
    at.remove();
});

// Private conversations (js/WebrootAssistPrivate.js, docs/ai/Assist.md "Private conversations")
const lock = async () => {
    $("#m-assist-private").click();
    await settle();
    const said = $("#m-assist-private-menu").textContent;
    $("#m-assist-private-choose").click();
    await settle();
    return said;
};

test("the lock says what private does; chosen before the first message it goes with that and the place its user was told of", async () => {
    await open(Object.assign({}, ASSIST, { private: { days: 7, goesTo: { model: "Big", endpoint: "far", told: "far 0" } } }));
    assert.equal($("#m-assist-private").dataset.assistPrivate, "off");
    assert.equal($("#m-assist-private-line"), null);
    assert.equal(assist.besidePrivate(), null);
    const said = await lock();
    assert.match(said, /deleted 7 days after its last message/);
    assert.match(said, /goes to Big at far, which is not on this server/);
    assert.deepEqual(made("private"), [], "no conversation to tell yet");
    assert.match($("#m-assist-private-line").textContent, /^lockPrivate, deleted .*goes to Big/);
    assert.deepEqual(assist.besidePrivate(), { private: true, privateTold: "far 0" });
    answers.turn = () => ({ conversationId: "C1", runId: "R1", state: "TASK_STATE_WORKING" });
    await assist.send("My salary");
    const turn = made("turn")[0];
    assert.deepEqual([turn.private, turn.privateTold], [true, "far 0"]);
    assert.equal(s.convo.privacy.on, true);
    assert.deepEqual(assist.besidePrivate(), { conversationId: "C1" });
    await assist.send("And more");
    assert.equal(made("turn")[1].private, undefined, "the conversation is private already");
    // a new one is not
    assist.newConversation();
    await settle();
    assert.equal($("#m-assist-private").dataset.assistPrivate, "off");
});

test("in a conversation the server hears of private at once; a refusal, another tab's choice and a worker's thread", async () => {
    const state = (on) => ({ on, offered: true, days: 7, since: 1, deleteAfter: on ? 1790000000000 : null, goesTo: null });
    await open(Object.assign({}, ASSIST, { private: { days: 7, goesTo: null } }));
    read("assist", { mode: "manual", run: null });
    s.convo.privacy = state(false);
    await settle();
    answers.private = (params) => ({ conversationId: "C1", private: state(params.private) });
    assert.match(await lock(), /already sent to a model elsewhere stays there/);
    assert.deepEqual(made("private").map((call) => [call.conversationId, call.private]), [["C1", true]]);
    assert.equal($("#m-assist-private").dataset.assistPrivate, "on");
    assert.match($("#m-assist-private-line").textContent, /2026/);
    const kept = assist.privacy.facts(Object.assign(state(true), { keeps: { memories: 2, lessons: 0 } }), true).join(" ");
    assert.match(kept, /stays in Memory, where you can forget it: 2\./);
    assert.doesNotMatch(kept, /approved stay for everyone/);
    assist.onSignal({ conversationId: "C1", event: "private.changed", private: state(false) });
    await settle();
    assert.equal($("#m-assist-private-line"), null);
    assist.call = ((call) => (name, params, method) => (name === "private" ? Promise.reject({ status: 500, errors: "busy" }) : call(name, params, method)))(assist.call);
    await lock();
    assert.deepEqual([s.error, s.convo.privacy.on, s.convo.privatePosting], ["busy", false, false]);
    s.convo.privacy = Object.assign(state(false), { offered: false });
    await settle();
    assert.equal($("#m-assist-private"), null, "a worker's goes by its manager's");
});

test("openAt: a page's button opens an agent the picker does not show, its text after what was typed, its state with the first turn alone, and sends nothing", async () => {
    const HELPER = { agentId: "helper", name: "Helper", listed: false, modes: [] };
    await open(ASSIST, HELPER);
    assert.equal($(".m-assist-agent"), null, "one agent to pick is no choice");
    assist.closeDrawer();
    s.draft = "My own words";
    s.attachments = [{ key: "f1", attachmentId: "F1", name: "count.txt", status: "ready" }];
    // not offered to this user, or Assist off: nothing changes, and no other agent takes its place
    assert.equal(assist.openAt("missing", { text: "Hello" }), false);
    s.available = false;
    assert.equal(assist.openAt("helper", { text: "Hello" }), false);
    s.available = true;
    assert.deepEqual([s.agentId, s.draft, s.open], ["assist", "My own words", false]);

    assert.equal(assist.openAt("helper", { text: "What waits here?", state: { station: "Dock 3" } }), true);
    await settle();
    assert.ok($(".m-assist-agent"), "while it is the current one it is in the picker");
    assert.deepEqual([s.agentId, s.draft, s.open], ["helper", "My own words What waits here?", true]);
    assert.deepEqual(s.attachments.map((file) => file.attachmentId), ["F1"], "the file of the question not sent yet stays with it");
    assert.equal(made("turn").length, 0, "the user sends it");
    // again, in the empty conversation of that agent: the same one, with the new state
    const key = s.convo.key;
    s.draft = "";
    assert.equal(assist.openAt("helper", { text: "And there?", state: { station: "Dock 4", password: "x" } }), true);
    assert.equal(s.convo.key, key);
    assert.equal(s.draft, "And there?");

    answers.turn = () => ({ conversationId: "C9", runId: "R9", state: "TASK_STATE_WORKING" });
    await assist.send(s.draft, true);
    assert.equal(assist.currentPageState().state, undefined, "a page the user goes to meanwhile is told of without it");
    await assist.send("Go on", true);
    const turns = made("turn");
    assert.equal(turns[0].agentId, "helper");
    assert.deepEqual(turns[0].state.state, { station: "Dock 4" });
    assert.deepEqual(turns[0].attachments, ["F1"]);
    assert.equal(turns[1].state.state, undefined, "the page says its own from then on");
    // a conversation with something in it is left as it is: a new one begins
    s.draft = "";
    s.attachments = [{ key: "f2", attachmentId: "F2", name: "other.txt", status: "ready" }];
    assert.equal(assist.openAt("helper"), true);
    assert.equal(s.convo.conversationId, null);
    assert.equal(s.draft, "");
    assert.equal(s.attachments.length, 0, "a file of a conversation that goes on is not this one's");
    assist.newConversation();
});

test("with only agents that a page opens, a message is not sent to one the user is not offered: that is said, and it is kept", async () => {
    await open({ agentId: "helper", name: "Helper", listed: false, modes: [] });
    s.agentId = null;
    s.draft = "What waits?";
    await settle();
    const button = $("#m-assist-composer textarea");
    button.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    await settle();
    assert.equal(made("turn").length, 0);
    assert.deepEqual([s.draft, s.error], ["What waits?", assist.labels.noAgentHere]);
    assert.equal(assist.openAt("helper"), true);
    assert.deepEqual([s.agentId, s.draft, s.error], ["helper", "What waits?", ""]);
    assist.newConversation();
});

test("an agent reached by its name only is no agent a tab starts with, whatever page it is on", () => {
    const agents = [{ agentId: "a", listed: false, startPath: "/apps/dev" }, { agentId: "b", startPath: "/apps" }];
    assert.equal(assist.firstAgent(agents).agentId, "b");
    assert.equal(assist.firstAgent(agents.slice(0, 1)), null);
    assert.equal(assist.agentForPath(agents, "/qapps/dev/Workspace"), null);
});
