// Assist, in the page. Was js/WebrootAssist.test.js.
// WebrootVue.qvt.js starts the Vue app only when the page has #moqui-config plus Vue and Quasar. This page has none of those.
// Assist loads before WebrootVue.qvt.js, so qvt.registerLate still sees components registered later.
const assist = moqui.assist;
const marked = globalThis.marked;
const compiler = globalThis.VueCompilerDOM;
const qvt = moqui.qvt;
const palette = moqui.shellPalette;

const ctx = { clientId: "tab-a", followOn: true };
const ev = (seq, type, payload) => ({ seq, type, payload: payload || {} });
// a conversation with an active run R1 that the tab streams from its start
const streaming = () => {
    const state = assist.emptyState();
    state.conversationId = "C1";
    state.activeRunId = "R1";
    state.seq.R1 = 0;
    state.floor.R1 = 0;
    return state;
};

test("text deltas and chunks append by (messageId, part, offset): only the new suffix, a delta past the end waits", () => {
    const state = streaming();
    assert.deepEqual(assist.apply(state, "R1", ev(1, "message.start", { messageId: "M1", role: "assistant" }), ctx), []);
    assist.apply(state, "R1", ev(null, "text.delta", { messageId: "M1", part: 0, offset: 0, text: "Hel" }), ctx);
    assist.apply(state, "R1", ev(null, "text.delta", { messageId: "M1", part: 0, offset: 3, text: "lo" }), ctx);
    // a delta seen twice, and one that overlaps
    assist.apply(state, "R1", ev(null, "text.delta", { messageId: "M1", part: 0, offset: 3, text: "lo" }), ctx);
    assist.apply(state, "R1", ev(null, "text.delta", { messageId: "M1", part: 0, offset: 4, text: "o, w" }), ctx);
    const item = state.items.find((one) => one.messageId === "M1");
    assert.equal(item.parts[0].text, "Hello, w");
    // a delta past the end (one was missed) is not applied; the stored chunk brings the text
    assist.apply(state, "R1", ev(null, "text.delta", { messageId: "M1", part: 0, offset: 12, text: "!!" }), ctx);
    assert.equal(item.parts[0].text, "Hello, w");
    assist.apply(state, "R1", ev(2, "text.chunk", { messageId: "M1", part: 0, offset: 0, text: "Hello, world" }), ctx);
    assert.equal(item.parts[0].text, "Hello, world");
    assist.apply(state, "R1", ev(null, "text.delta", { messageId: "M1", part: 0, offset: 12, text: "!!" }), ctx);
    assert.equal(item.parts[0].text, "Hello, world!!");
    assert.deepEqual(assist.apply(state, "R1", ev(3, "part.done", { messageId: "M1", part: 0, length: 14 }), ctx), []);
    assert.equal(item.parts[0].done, true);
    // a part.done longer than the text, or a stored chunk past the end, reads the conversation again
    assert.deepEqual(assist.apply(state, "R1", ev(4, "part.done", { messageId: "M1", part: 0, length: 20 }), ctx), [{ kind: "refresh" }]);
    assert.deepEqual(assist.apply(state, "R1", ev(5, "text.chunk", { messageId: "M1", part: 1, offset: 5, text: "x" }), ctx), [{ kind: "refresh" }]);
    // step.restart drops the text streamed for the message
    assist.apply(state, "R1", ev(6, "step.restart", { messageId: "M1", attempt: 2 }), ctx);
    assert.equal(item.parts[0].text, "");
});

test("stored events: a sequence seen is dropped, a gap asks for a catch-up and changes nothing, live events have no sequence", () => {
    const state = streaming();
    assist.apply(state, "R1", ev(1, "run.state", { runId: "R1", state: "TASK_STATE_WORKING", statusId: "AgrWorking" }), ctx);
    assert.equal(state.seq.R1, 1);
    assert.deepEqual(assist.apply(state, "R1", ev(1, "run.state", { state: "TASK_STATE_FAILED" }), ctx), [], "the same event again");
    assert.equal(state.runs.R1.state, "TASK_STATE_WORKING");
    assert.deepEqual(assist.apply(state, "R1", ev(4, "message.start", { messageId: "M9" }), ctx), [{ kind: "gap", runId: "R1", after: 1 }]);
    assert.equal(state.seq.R1, 1);
    assert.equal(state.items.length, 0);
    // the catch-up's events in order
    [ev(2, "message.start", { messageId: "M9" }), ev(3, "text.chunk", { messageId: "M9", part: 0, offset: 0, text: "Hi" }), ev(4, "part.done", { messageId: "M9", part: 0, length: 2 })]
        .forEach((event) => assert.deepEqual(assist.apply(state, "R1", event, ctx), []));
    assert.equal(state.seq.R1, 4);
    assert.equal(state.items[0].parts[0].text, "Hi");
    // a live event changes no sequence
    assist.apply(state, "R1", ev(null, "reasoning.delta", { messageId: "M9", text: "thinking" }), ctx);
    assert.equal(state.seq.R1, 4);
    assert.equal(state.live.M9.reasoning, "thinking");
    assert.equal(assist.apply(state, "R1", null, ctx).length, 0);
});

test("a snapshot: the server's items, runs and cards; this tab's unanswered message kept; a replay after it adds nothing twice", () => {
    const state = assist.emptyState();
    assist.addOutgoing(state, "m-local", "Still sending");
    const json = {
        conversation: { conversationId: "C1", title: "Say hello", agentId: "assist" },
        activeRun: { runId: "R1", state: "TASK_STATE_WORKING", statusId: "AgrWorking", lastEventSeq: 6, stepCount: 1 },
        runs: [{ runId: "R0", state: "TASK_STATE_COMPLETED", stepCount: 2, inputTokens: 100, outputTokens: 20, activeSeconds: 3, cost: null }],
        items: [
            { messageId: "U0", seq: 1, role: "user", runId: "R0", clientMessageId: "m-0", parts: [{ part: 1, kind: "text", text: "First" }] },
            { messageId: "A0", seq: 2, role: "assistant", runId: "R0", parts: [{ part: 1, kind: "text", text: "Done." }] },
            { messageId: "U1", seq: 3, role: "user", runId: "R1", clientMessageId: "m-1", parts: [{ part: 1, kind: "text", text: "Say hello" }] },
            { messageId: "A1", seq: 4, role: "assistant", runId: "R1", parts: [{ part: 1, kind: "text", text: "Hello" },
                { part: 2, kind: "tool-call", toolCallId: "T1", name: "screen", arguments: "{\"action\":\"go\"}", status: "AgtcDone" }] },
            { messageId: "X1", seq: 5, role: "tool", runId: "R1", parts: [{ part: 1, kind: "tool-result", toolCallId: "T1", name: "screen", isError: false, text: "on Orders" }] }
        ],
        pending: { approvals: [{ approvalId: "AP1", toolCallId: "T2", summary: "Update order", changes: [{ field: "statusId", label: "Status", current: "Open", proposed: "Closed" }] }],
            questions: [], handoffs: [], queued: [{ inputId: "IN1", text: "Also this", clientMessageId: "m-2" }] },
        follow: { clientId: "tab-a", contextVersion: 3, following: true }
    };
    assist.snapshot(state, json, ctx);
    assert.equal(state.conversationId, "C1");
    assert.equal(state.activeRunId, "R1");
    assert.equal(state.seq.R1, 0, "a run first seen replays from its start");
    assert.equal(state.floor.R1, 6, "with its page actions until now never applied");
    assert.deepEqual(state.follow, { clientId: "tab-a", contextVersion: 3, following: true });
    assert.equal(state.contextVersion, 3);
    assert.equal(state.approvals.AP1.status, "pending");
    assert.deepEqual(state.results.T1, { status: "done", isError: false, text: "on Orders", name: "screen", brief: "", images: [] });
    assert.deepEqual(state.items.map((item) => item.messageId || item.clientMessageId), ["U0", "A0", "U1", "A1", "X1", "m-local"]);
    // the replay: the streamed text the snapshot has, the tool call it has; then what is new
    [ev(1, "run.state", { state: "TASK_STATE_WORKING" }), ev(2, "message.start", { messageId: "A1" }),
        ev(3, "text.chunk", { messageId: "A1", part: 0, offset: 0, text: "Hello" }),
        ev(4, "tool.call", { toolCallId: "T1", messageId: "A1", name: "screen", arguments: "{}" }),
        ev(5, "tool.result", { toolCallId: "T1", name: "screen", status: "done", text: "on Orders" }),
        ev(6, "ui.navigate", { path: "/apps/Orders", clientId: "tab-a", contextVersion: 3 })]
        .forEach((event) => assert.deepEqual(assist.apply(state, "R1", event, ctx), []));
    const a1 = state.items.find((item) => item.messageId === "A1");
    assert.equal(a1.parts.filter((part) => part.kind === "text").map((part) => part.text).join(), "Hello");
    assert.equal(a1.parts.filter((part) => part.kind === "tool-call").length, 1);
    assert.deepEqual(state.chips, [], "a replayed page action is neither applied nor a chip");
    assist.apply(state, "R1", ev(7, "text.chunk", { messageId: "A1", part: 0, offset: 5, text: ", world" }), ctx);
    assert.equal(a1.parts[0].text, "Hello, world");
    // the same snapshot again, while streaming: the run keeps its place and the streamed text stays
    assist.snapshot(state, json, ctx);
    assert.equal(state.seq.R1, 7);
    assert.equal(state.items.find((item) => item.messageId === "A1").parts[0].text, "Hello, world");
    // the thread: the done line of the run that ended, the step with its result, the queued message at the end
    const rows = assist.threadRows(state);
    assert.deepEqual(rows.map((row) => row.kind), ["user", "text", "done", "user", "text", "step", "user", "queued"]);
    const done = rows.find((row) => row.kind === "done");
    assert.deepEqual([done.steps, done.tokens, done.seconds, done.cost], [2, 120, 3, null]);
    assert.equal(assist.doneText(done), "2 steps · 120 tokens · 3s");
    const step = rows.find((row) => row.kind === "step");
    assert.deepEqual([step.status, step.result, step.title], ["done", "on Orders", "screen · go"]);
    assert.equal(rows[6].local, "sending");
    assert.equal(rows[7].text, "Also this");
    // another conversation's snapshot starts over
    assist.snapshot(state, { conversation: { conversationId: "C2" }, items: [] }, ctx);
    assert.deepEqual([state.conversationId, state.items.length, state.activeRunId], ["C2", 0, null]);
});

test("a decided approval comes on its tool call and is drawn collapsed after a snapshot; one step is a step", () => {
    const state = assist.emptyState();
    assist.snapshot(state, {
        conversation: { conversationId: "C2" },
        runs: [{ runId: "R1", state: "TASK_STATE_COMPLETED", stepCount: 1 }],
        items: [{ messageId: "A1", seq: 2, role: "assistant", runId: "R1", parts: [{ part: 1, kind: "tool-call", toolCallId: "T1", name: "screen",
            arguments: "{}", status: "AgtcDone", approvalId: "AP1", approval: { approvalId: "AP1", toolCallId: "T1", summary: "Save the order", status: "executed" } }] }],
        pending: { approvals: [], questions: [], handoffs: [], queued: [] }
    }, { clientId: "tab-a" });
    assert.deepEqual([state.approvals.AP1.status, state.approvals.AP1.toolCallId, state.approvals.AP1.summary], ["executed", "T1", "Save the order"]);
    const done = assist.threadRows(state).find((row) => row.kind === "done");
    assert.equal(assist.doneText(done), "1 step");
    assert.equal(assist.doneText(Object.assign({}, done, { cost: "0" })), "1 step", "no cost of nothing");
    // a step of the screen tool by its press and page, one waiting for the user by its own status
    assert.equal(assist.stepTitle("screen", '{"go":"/apps/Orders/Edit","set":{"Name":"A"},"do":"Save"}'), "screen · Save on /apps/Orders/Edit");
    assert.equal(assist.stepTitle("screen", '{"go":"/apps/Orders"}'), "screen · /apps/Orders");
    assert.equal(assist.stepStatus("AgtcAwaiting"), "waiting");
});

test("follow from a call's answer (decide, context): the owner and version taken, the tab's version never lower", () => {
    const state = assist.emptyState();
    // a tab that navigated without reporting (it was not the owner) is ahead of the server: decide sends its version and keeps it
    state.contextVersion = 5;
    assist.takeFollow(state, { clientId: "tab-b", contextVersion: 5 }, "tab-b");
    assert.deepEqual([state.follow.following, state.contextVersion], [true, 5]);
    // one that is behind takes the server's
    state.contextVersion = 1;
    assist.takeFollow(state, { clientId: "tab-b", contextVersion: 3 }, "tab-b");
    assert.equal(state.contextVersion, 3);
    // the events of the hand-off, stamped with what the server took, apply in this tab
    assert.equal(assist.follow.applies(state, "R1", { seq: 4, type: "ui.navigate", payload: { clientId: "tab-b", contextVersion: 3 } }, { clientId: "tab-b", followOn: true }), true);
    assist.takeFollow(state, { clientId: "tab-a", contextVersion: 4 }, "tab-b");
    assert.equal(state.follow.following, false);
});

test("the stream's back-off: 500 ms doubling to at most 15 s", () => {
    assert.deepEqual([1, 2, 3, 4, 5, 6, 10].map((attempts) => assist.backoff(attempts)), [500, 1000, 2000, 4000, 8000, 15000, 15000]);
});

test("a message: sending, then the run's or queued; a queued one folds into the history; a failed send keeps its id", () => {
    const state = assist.emptyState();
    assist.addOutgoing(state, "m-1", "Hello");
    assert.equal(assist.threadRows(state)[0].local, "sending");
    assist.turnAnswered(state, "m-1", { conversationId: "C1", runId: "R1", state: "TASK_STATE_SUBMITTED", statusId: "AgrSubmitted", queued: false,
        follow: { clientId: "tab-a", contextVersion: 2 } }, ctx);
    assert.deepEqual([state.conversationId, state.activeRunId, state.seq.R1, state.floor.R1], ["C1", "R1", 0, 0]);
    assert.deepEqual(state.follow, { clientId: "tab-a", contextVersion: 2, following: true }, "sending a turn makes the tab the follow owner");
    assert.equal(state.contextVersion, 2);
    assert.equal(state.items[0].local, null);
    // a second message while the run works is queued
    assist.addOutgoing(state, "m-2", "Also this");
    assist.turnAnswered(state, "m-2", { conversationId: "C1", runId: "R1", queued: true }, ctx);
    assert.deepEqual(assist.threadRows(state).map((row) => row.kind), ["user", "queued"]);
    // the conversation names its input; the run folds it in
    assist.snapshot(state, { conversation: { conversationId: "C1" }, activeRun: { runId: "R1", state: "TASK_STATE_WORKING", lastEventSeq: 1 },
        items: [{ messageId: "U1", role: "user", runId: "R1", clientMessageId: "m-1", parts: [{ part: 1, kind: "text", text: "Hello" }] }],
        pending: { queued: [{ inputId: "IN2", clientMessageId: "m-2", text: "Also this" }] } }, ctx);
    assert.deepEqual(assist.threadRows(state).map((row) => row.kind + ":" + row.text), ["user:Hello", "queued:Also this"]);
    assist.apply(state, "R1", ev(1, "run.state", { state: "TASK_STATE_WORKING" }), ctx);
    assert.deepEqual(assist.apply(state, "R1", ev(2, "input.folded", { inputId: "IN2", kind: "message" }), ctx), []);
    assert.deepEqual(assist.threadRows(state).map((row) => row.kind + ":" + row.text), ["user:Hello", "user:Also this"]);
    assert.deepEqual(assist.apply(state, "R1", ev(3, "input.folded", { inputId: "IN9" }), ctx), [{ kind: "refresh" }], "an input it does not know");
    // a send that failed shows so, with its client message id for Retry
    assist.addOutgoing(state, "m-3", "Lost");
    assist.turnFailed(state, "m-3", "network");
    const failed = assist.threadRows(state).find((row) => row.clientMessageId === "m-3");
    assert.deepEqual([failed.local, failed.error], ["failed", "network"]);
});

test("a user-only failed run shows its reason and terminal turn answers refresh stored recovery data", async () => {
    const reason = "feature assist has no usable model: model default has no provider model name";
    const snapshot = { conversation: { conversationId: "C-failed" },
        runs: [{runId: "R-failed", state: "TASK_STATE_FAILED", errorCode: "model_unavailable", errorText: reason}],
        items: [{messageId: "U-failed", role: "user", runId: "R-failed", clientMessageId: "m-failed",
            parts: [{kind: "text", text: "Explain this record"}]}] };
    const reopened = assist.emptyState();
    assist.snapshot(reopened, snapshot, ctx);
    const rows = assist.threadRows(reopened);
    assert.deepEqual(rows.map(row => row.kind), ["user", "done"]);
    assert.deepEqual([rows[1].failed, rows[1].errorText, rows[1].runId], [true, reason, "R-failed"]);
    assert.match(assist.components["m-assist-thread"].template, /v-if="row.failed && !row.woken"[^>]*data-assist-action="retry"/);

    // a turn that a change began says so, and has no message to send again
    const begun = assist.emptyState();
    assist.snapshot(begun, {conversation: {conversationId: "C-woken"}, runs: [{runId: "R-woken", state: "TASK_STATE_FAILED", errorText: reason, woken: true}],
        items: [{messageId: "A-woken", role: "assistant", runId: "R-woken", parts: [{kind: "text", text: "One moment"}, {kind: "text", text: "It failed"}]}]}, ctx);
    const wokenRows = assist.threadRows(begun);
    assert.deepEqual(wokenRows.map(row => row.kind), ["note", "text", "text", "done"]);
    assert.deepEqual([wokenRows[0].text, wokenRows[3].woken], [assist.labels.wokenByWatch, true]);

    for (const [state, completed] of [["TASK_STATE_CANCELED", false], ["TASK_STATE_COMPLETED", true]]) {
        const ended = assist.emptyState();
        assist.snapshot(ended, {...snapshot, runs: [{runId: "R-failed", state, stepCount: 1}]}, ctx);
        const done = assist.threadRows(ended)[1];
        assert.deepEqual([done.failed, done.completed], [false, completed]);
        assert.equal(assist.doneText(done), completed ? "1 step" : "Canceled · 1 step");
    }

    const saved = {};
    ["state", "call", "refresh", "refreshTasks", "ensureStream", "currentPageState"].forEach(key => { saved[key] = assist[key]; });
    const calls = [];
    let refreshed = Promise.resolve(), streams = 0, taskRefreshes = 0;
    try {
        assist.state = Object.assign({}, saved.state, {convo: assist.emptyState(), error: ""});
        assist.addOutgoing(assist.state.convo, "m-failed", "Explain this record");
        assist.currentPageState = () => ({});
        assist.call = (name) => {
            calls.push(name);
            return Promise.resolve(name === "turn"
                ? {conversationId: "C-failed", runId: "R-failed", state: "TASK_STATE_FAILED"} : snapshot);
        };
        assist.refresh = () => { refreshed = assist.load("C-failed", {onlyIf: "C-failed"}); };
        assist.refreshTasks = () => { taskRefreshes++; };
        assist.ensureStream = () => { if (assist.state.convo.activeRunId) streams++; };
        await assist.sendTurn("m-failed", "Explain this record", []);
        await refreshed;
        assert.deepEqual(calls, ["turn", "conversation"]);
        assert.equal(streams, 0);
        assert.equal(taskRefreshes, 1);
        const current = assist.threadRows(assist.state.convo);
        assert.deepEqual(current.map(row => row.kind), ["user", "done"]);
        assert.equal(current[1].errorText, reason);
    } finally {
        Object.assign(assist, saved);
    }
});

test("card lifecycles: an approval requested and decided, a question asked and answered, a hand-off started and done", () => {
    const state = streaming();
    let seq = 0;
    const next = (type, payload) => assist.apply(state, "R1", ev(++seq, type, payload), ctx);
    next("message.start", { messageId: "M1" });
    next("tool.call", { toolCallId: "T1", messageId: "M1", name: "screen", arguments: { action: "do" }, classification: "write" });
    next("approval.requested", { approvalId: "AP1", runId: "R1", toolCallId: "T1", classification: "write", targetKind: "screen", summary: "Save order",
        changes: [{ field: "name", label: "Name", current: "A", proposed: "B" }], canEdit: true, canPreview: false });
    assert.deepEqual(next("run.state", { state: "TASK_STATE_AUTH_REQUIRED", pauseKind: "AgpsApproval", pauseRef: "AP1" }), [{ kind: "paused", runId: "R1" }]);
    assert.equal(state.approvals.AP1.status, "pending");
    assert.equal(state.status, assist.labels.waitingApproval);
    assert.equal(state.activeRunId, "R1", "a paused run is still the active one");
    next("approval.decided", { approvalId: "AP1", toolCallId: "T1", decision: "approve", status: "approved", channel: "drawer" });
    assert.equal(state.approvals.AP1.status, "approved");
    // a run that waits for a command goes on by itself: its stream stays open, and its last line comes meanwhile
    assert.deepEqual(next("run.state", { state: "TASK_STATE_INPUT_REQUIRED", pauseKind: "AgpsWait", pauseRef: "s1:40@1" }), []);
    assert.equal(state.status, assist.labels.waitingCommand);
    // as one that waits for a change to something it watches
    assert.deepEqual(next("run.state", { state: "TASK_STATE_INPUT_REQUIRED", pauseKind: "AgpsWatch", pauseRef: "watch@1" }), []);
    assert.equal(state.status, assist.labels.waitingWatch);
    assist.apply(state, "R1", { seq: null, type: "tool.output", payload: { toolCallId: "T1", line: "Compiling moqui" } }, ctx);
    assert.equal(state.output.T1, "Compiling moqui");
    next("run.state", { state: "TASK_STATE_WORKING" });
    // the model that judges the call loads first
    const loading = (is) => { assist.apply(state, "R1", { seq: null, type: "auto.loading", payload: { toolCallId: "T1", loading: is } }, ctx); return state.status; };
    assert.deepEqual([loading(true), loading(false) === assist.labels.judgeLoading, loading(true)], [assist.labels.judgeLoading, false, assist.labels.judgeLoading]);
    next("tool.result", { toolCallId: "T1", name: "screen", status: "done", text: "saved" });
    assert.notEqual(state.status, assist.labels.judgeLoading);
    assert.equal(assist.stepOf(state, "T1").status, "done");
    // a decision with no status comes from its kind
    next("approval.requested", { approvalId: "AP2", toolCallId: "T2", summary: "Delete" });
    next("approval.decided", { approvalId: "AP2", decision: "reject", feedback: "Not that one" });
    assert.deepEqual([state.approvals.AP2.status, state.approvals.AP2.feedback], ["rejected", "Not that one"]);
    next("approval.decided", { approvalId: "AP9", decision: "expire" });
    assert.equal(state.approvals.AP9.status, "expired");
    // a question and the budget question
    next("question.asked", { questionId: "Q1", toolCallId: "T3", text: "Which one?", options: [{ label: "A", recommended: true }, { label: "B" }], surface: "drawer" });
    assert.equal(state.questions.Q1.status, "open");
    assert.equal(state.status, assist.labels.working);
    next("question.answered", { toolCallId: "T3", answer: "A" });
    assert.deepEqual([state.questions.Q1.status, state.questions.Q1.answer], ["answered", "A"]);
    next("question.asked", { questionId: "Q2", text: "Continue?", choices: ["continue", "stop"], kind: "budget" });
    assert.deepEqual(state.questions.Q2.options.map((option) => option.label), ["continue", "stop"]);
    next("question.answered", { questionId: "Q2", continue: true });
    assert.equal(state.questions.Q2.status, "answered");
    // a hand-off for this tab and page is followed; its end is kept
    const started = next("handoff.started", { handoffId: "H1", approvalId: "AP3", path: "/apps/Orders/Edit", form: "EditOrder", transition: "updateOrder",
        values: [{ field: "name", label: "Name", value: "B" }], clientId: "tab-a", contextVersion: 0 });
    assert.equal(started.length, 1);
    assert.equal(started[0].kind, "follow");
    assert.equal(state.handoffs.H1.status, "watching");
    next("handoff.done", { handoffId: "H1", approvalId: "AP3", outcome: "saved", values: { name: "B" } });
    assert.equal(state.handoffs.H1.status, "saved");
    // the run ends: no active run, its messages stream no more
    assert.deepEqual(next("run.done", { runId: "R1", state: "TASK_STATE_COMPLETED", result: { text: "Done", messageId: "M1" } }), [{ kind: "ended", runId: "R1" }]);
    assert.equal(state.activeRunId, null);
    assert.equal(state.items[0].streaming, false);
    assert.equal(state.status, "");
});

test("a snapshot read before a card came does not take it away; one read after it says what there is", () => {
    const state = assist.emptyState();
    const read = (lastEventSeq, pending) => assist.snapshot(state, { conversation: { conversationId: "C1" }, items: [],
        activeRun: { runId: "R1", state: "TASK_STATE_WORKING", lastEventSeq }, runs: [], pending: pending || {} }, ctx);
    read(0);
    assist.apply(state, "R1", ev(1, "run.state", { state: "TASK_STATE_WORKING" }), ctx);
    assist.apply(state, "R1", ev(2, "approval.requested", { approvalId: "AP1", toolCallId: "T1" }), ctx);
    assist.apply(state, "R1", ev(3, "question.asked", { questionId: "Q1", toolCallId: "T2", text: "Which one?" }), ctx);
    // asked for as the run before it ended, and answered late
    read(1);
    assert.deepEqual([state.approvals.AP1.status, state.questions.Q1.status], ["pending", "open"]);
    assist.apply(state, "R1", ev(4, "approval.decided", { approvalId: "AP1", decision: "approve" }), ctx);
    read(3, { approvals: [{ approvalId: "AP1", toolCallId: "T1" }], questions: [{ questionId: "Q1", toolCallId: "T2" }] });
    assert.deepEqual([state.approvals.AP1.status, state.questions.Q1.status], ["approved", "open"], "not asked for again once it is decided");
    read(4);
    assert.deepEqual([state.approvals, state.questions], [{}, {}], "what the server no longer has goes");
});

test("follow: only the owner tab, with follow on, for its page version and past the replay floor; the rest are chips", () => {
    const state = streaming();
    state.contextVersion = 4;
    const nav = (seq, payload) => ev(seq, "ui.navigate", Object.assign({ path: "/apps/Orders", title: "Orders", clientId: "tab-a", contextVersion: 4 }, payload));
    assert.equal(assist.follow.applies(state, "R1", nav(1), ctx), true);
    assert.equal(assist.follow.applies(state, "R1", nav(1, { clientId: "tab-b" }), ctx), false, "another tab's");
    assert.equal(assist.follow.applies(state, "R1", nav(1, { contextVersion: 3 }), ctx), false, "minted before the user moved");
    assert.equal(assist.follow.applies(state, "R1", nav(1), { clientId: "tab-a", followOn: false }), false, "follow off");
    assert.equal(assist.follow.applies(state, "R1", nav(null), ctx), false, "a page action is a stored event");
    state.floor.R1 = 5;
    assert.equal(assist.follow.applies(state, "R1", nav(5), ctx), false, "a replay after a reload");
    assert.equal(assist.follow.applies(state, "R1", nav(6), ctx), true);
    state.floor.R1 = 0;
    // in the reducer: the effect for this tab, a chip for another's
    assert.deepEqual(assist.apply(state, "R1", nav(1), ctx).map((effect) => effect.kind), ["follow"]);
    assert.deepEqual(assist.apply(state, "R1", nav(2, { clientId: "tab-b", title: "SO10023" }), ctx), []);
    assert.deepEqual(state.chips.map((chip) => [chip.kind, chip.label]), [["navigate", "SO10023"]]);
    assist.apply(state, "R1", ev(3, "ui.fill", { field: "name", label: "Name", value: "x", clientId: "tab-b", contextVersion: 4 }), ctx);
    assist.apply(state, "R1", ev(4, "ui.dialog", { id: "D1", title: "Edit", open: true, clientId: "tab-b", contextVersion: 4 }), ctx);
    assert.deepEqual(state.chips.map((chip) => chip.kind), ["navigate", "fill", "dialog"]);
    for (let i = 5; i < 12; i++) assist.apply(state, "R1", ev(i, "ui.fill", { field: "f" + i, clientId: "tab-b", contextVersion: 4 }), ctx);
    assert.equal(state.chips.length, 5, "at most five chips");
    assist.apply(state, "R1", nav(12, { clientId: "tab-b", title: "Next" }), ctx);
    assert.deepEqual(state.chips.map((chip) => chip.label), ["Next"], "a navigation starts the chips over");
    // contextVersion: the user's own navigation raises it past the server's
    state.follow.contextVersion = 7;
    assert.equal(assist.nextContextVersion(state), 8);
    assert.equal(assist.nextContextVersion(state), 9);
    assert.equal(assist.follow.applies(state, "R1", nav(13, { contextVersion: 8 }), ctx), false);
    assert.equal(assist.follow.applies(state, "R1", nav(13, { contextVersion: 9 }), ctx), true);
});

// forms as gatherForms reads them, in DOM order
const form = (name, extra) => Object.assign({ name, id: name, dialog: null, inReach: true, fields: ["name", "description"], types: {}, multi: false }, extra);

test("follow.locate over merged names: the qvt id, else the name or name_<n> by occurrence within the scope", () => {
    // a merged render: a section-iterate's form EditItem once per entry, EditItem_0 and EditItem_1, and a plain form
    const forms = [form("FindItems", { inReach: true }), form("EditItem_0"), form("EditItem_1"), form("Note")];
    assert.equal(assist.follow.locate({ scope: "page", form: "EditItem", domId: "EditItem_1", occurrence: 1, field: "name" }, forms).index, 2);
    // the tui id may name the entry the page does not have: then the occurrence among the forms of the name
    assert.equal(assist.follow.locate({ scope: "page", form: "EditItem", domId: "EditItem_9", occurrence: 0, field: "name" }, forms).index, 1);
    assert.equal(assist.follow.locate({ scope: "page", form: "EditItem", occurrence: 1, field: "name" }, forms).index, 2);
    assert.deepEqual(assist.follow.locate({ scope: "page", form: "Note", domId: "Note", occurrence: 0, field: "description" }, forms),
        { ok: true, form: Object.assign({ index: 3 }, forms[3]), index: 3, field: "description" });
    assert.deepEqual(assist.follow.locate({ scope: "page", form: "Missing", field: "name" }, forms), { ok: false, reason: "none" });
    // one candidate takes any occurrence; several and an occurrence past them is none
    assert.equal(assist.follow.locate({ form: "Note", occurrence: 3, field: "name" }, forms).index, 3);
    assert.equal(assist.follow.locate({ form: "EditItem", occurrence: 5, field: "name" }, forms).ok, false);
    // a name that is a prefix of another is not that other
    assert.equal(assist.follow.locate({ form: "Edit", field: "name" }, forms).ok, false);
});

test("follow.locate: static renders repeat the bare name, dialogs are their own scope, list rows and headers", () => {
    // a static render: the same id twice, in DOM order
    const statics = [form("EditItem"), form("EditItem")];
    assert.equal(assist.follow.locate({ scope: "page", form: "EditItem", domId: "EditItem_1", occurrence: 1, field: "name" }, statics).index, 1);
    assert.equal(assist.follow.locate({ scope: "page", form: "EditItem", domId: "EditItem", occurrence: 1, field: "name" }, statics).index, 1);
    assert.equal(assist.follow.locate({ scope: "page", form: "EditItem", domId: "EditItem", occurrence: 0, field: "name" }, statics).index, 0);
    // a dialog: the form of that dialog, not the page's of the same name; the page's first for page
    const withDialog = [form("EditItem"), form("EditItem", { dialog: "EditDialog" }), form("EditItem", { dialog: "OtherDialog" })];
    assert.equal(assist.follow.locate({ scope: "dialog", dialog: "EditDialog", form: "EditItem", occurrence: 0, field: "name" }, withDialog).index, 1);
    assert.equal(assist.follow.locate({ scope: "dialog", dialog: "OtherDialog", form: "EditItem", occurrence: 0, field: "name" }, withDialog).index, 2);
    assert.equal(assist.follow.locate({ scope: "page", form: "EditItem", occurrence: 0, field: "name" }, withDialog).index, 0);
    assert.equal(assist.follow.locate({ scope: "dialog", dialog: "Gone", form: "EditItem", field: "name" }, withDialog).ok, false);
    // list rows: the row form <list>_<row>, else the multi form's <field>_<row>
    const rows = [form("ItemList_header", { fields: ["name", "name_op"] }), form("ItemList_0"), form("ItemList_1")];
    const row = assist.follow.locate({ scope: "row", form: "ItemList", row: 1, field: "name" }, rows);
    assert.deepEqual([row.index, row.field], [2, "name"]);
    const multi = [form("ItemList", { multi: true, fields: ["name_0", "name_1", "_isMulti"] })];
    const multiRow = assist.follow.locate({ scope: "row", form: "ItemList", row: 1, field: "name" }, multi);
    assert.deepEqual([multiRow.index, multiRow.field], [0, "name_1"]);
    assert.equal(assist.follow.locate({ scope: "row", form: "ItemList", row: 7, field: "name" }, rows).ok, false);
    // the header find form of a list
    assert.equal(assist.follow.locate({ scope: "find", form: "ItemList_header", domId: "ItemList_header", occurrence: 0, field: "name_op" }, rows).index, 0);
    // refused: outside assistReach, a hidden, password or file field, a secret name, a field the form does not have
    const refused = [form("Shell", { inReach: false }), form("Edit", { fields: ["name", "token", "photo", "userId"], types: { photo: "file", userId: "hidden" } })];
    assert.equal(assist.follow.locate({ form: "Shell", field: "name" }, refused).reason, "reach");
    assert.equal(assist.follow.locate({ form: "Edit", field: "photo" }, refused).reason, "closed");
    assert.equal(assist.follow.locate({ form: "Edit", field: "userId" }, refused).reason, "closed");
    assert.equal(assist.follow.locate({ form: "Edit", field: "token" }, refused).reason, "secret");
    assert.equal(assist.follow.locate({ form: "Edit", field: "currentPassword" }, refused).reason, "secret");
    assert.equal(assist.follow.locate({ form: "Edit", field: "other" }, refused).reason, "field");
    assert.equal(assist.follow.locate({ form: "Edit" }, refused).ok, true, "a highlight of the form itself");
});

test("follow.unsaved: the changed values by qvt id, never a secret (not even read), no closed widget, capped", () => {
    const values = { name: "New", description: "Same", moquiSessionToken: "T", count: 3, tags: ["a", "b"], note: { nested: true }, photo: "x.png", userId: "U1" };
    Object.defineProperty(values, "password", { enumerable: true, get() { throw new Error("a secret was read"); } });
    Object.defineProperty(values, "apiKey", { enumerable: true, get() { throw new Error("a secret was read"); } });
    const forms = [{ id: "EditUser", values, original: { name: "Old", description: "Same", count: 2, tags: [] }, types: { photo: "file", userId: "hidden" } },
        { id: "Untouched", values: { a: "1" }, original: { a: "1" } }];
    assert.deepEqual(assist.follow.unsaved(forms), [{ domId: "EditUser", values: { name: "New", count: "3", tags: "a,b" }, dirty: ["name", "count", "tags"] }]);
    // the server's extra secret names
    assert.deepEqual(assist.follow.unsaved([{ id: "F", values: { pin: "1234", ok: "y" }, original: {} }], { contains: ["password"], endsWith: [], names: ["pin"] }),
        [{ domId: "F", values: { ok: "y" }, dirty: ["ok"] }]);
    // caps: forms, values per form, characters per value
    const many = Array.from({ length: 30 }, (v, i) => ({ id: "F" + i, values: { a: "x" }, original: {} }));
    assert.equal(assist.follow.unsaved(many).length, 20);
    const wide = {};
    for (let i = 0; i < 150; i++) wide["f" + i] = "v";
    assert.equal(assist.follow.unsaved([{ id: "W", values: wide, original: {} }])[0].dirty.length, 100);
    const long = assist.follow.unsaved([{ id: "L", values: { text: "y".repeat(5000) }, original: {} }], null, { maxValueChars: 10 });
    assert.equal(long[0].values.text, "yyyyyyyyyy");
    assert.deepEqual(assist.follow.unsaved([{ values: { a: "1" }, original: {} }]), [], "a form with no qvt id");
});

test("ai-opt-out: an opted-out field's value is not in the page state and is never filled, nor is a form in an opted-out section", () => {
    const forms = [{ id: "EditCase", name: "EditCase", inReach: true, fields: ["subject", "note"], types: {}, aiOff: ["note", "reason"],
        values: { subject: "New subject", note: "Confidential", reason_0: "Row secret", reasonable: "kept" }, original: {} },
    { id: "Statement", name: "Statement", inReach: true, fields: ["text"], types: {}, aiOffAll: true, values: { text: "Confidential" }, original: {} }];
    assert.deepEqual(assist.follow.unsaved(forms), [{ domId: "EditCase", values: { subject: "New subject", reasonable: "kept" }, dirty: ["subject", "reasonable"] }]);
    assert.equal(assist.follow.locate({ scope: "page", form: "EditCase", field: "subject" }, forms).ok, true);
    assert.deepEqual(assist.follow.locate({ scope: "page", form: "EditCase", field: "note" }, forms), { ok: false, reason: "aiOff" });
    assert.deepEqual(assist.follow.locate({ scope: "page", form: "Statement", field: "text" }, forms), { ok: false, reason: "aiOff" });
});

test("safePath: an application path with flat parameters; Java's validator cases and the rest refused", () => {
    const sp = (p, params) => assist.safePath(p, params);
    assert.deepEqual(sp("/apps/system/Security/UserAccount", { username: "john", active: true, page: 2 }),
        { ok: true, path: "/apps/system/Security/UserAccount", url: "/qapps/system/Security/UserAccount?username=john&active=true&page=2",
            parameters: { username: "john", active: "true", page: "2" } });
    assert.deepEqual(sp("/qapps/Orders?orderId=SO%2010&x=").parameters, { orderId: "SO 10" });
    assert.equal(sp("/qapps").url, "/qapps");
    assert.equal(sp("/apps/Orders", { empty: "", none: null }).url, "/qapps/Orders");
    assert.equal(assist.safePath("/apps/x", null, { linkBase: "/vapps" }).url, "/vapps/x");
    // Java's RequestTool.validatePath and AssistOpenUiNav.validatePath cases
    [["http://evil", "not a path from the root"], ["//evil", "a scheme or a host"], ["//evil.host/x", "a scheme or a host"], ["/foo/../bar", "a .. segment"],
        ["/foo/%2e%2e%2fsecret", "a .. segment"], ["/rest/s1/moqui", "not an application screen"], ["", "no path"], [null, "no path"],
        ["apps/x", "not a path from the root"], ["/apps/a b", "whitespace, a backslash or a control character"],
        ["/apps\\x", "whitespace, a backslash or a control character"], ["/apps/x\u0000", "whitespace, a backslash or a control character"],
        ["/apps/%0a", "whitespace, a backslash or a control character"], ["/apps/%5cx", "whitespace, a backslash or a control character"],
        ["/javascript:alert(1)", "a scheme"], ["/apps/data:text", "a scheme"], ["/apps/x/mailto:a@b", "a scheme"], ["/apps//evil", "a scheme or a host"],
        ["/apps/https://evil", "a scheme or a host"], ["/apps/x#frag", "an anchor"], ["/apps/%E0%A4%A", "not a valid path"], ["/apps/./x", "a .. segment"],
        ["/appsx/y", "not an application screen"], ["/apps/x?a=%E0%A4%A", "a query that does not decode"]]
        .forEach(([given, error]) => assert.deepEqual(sp(given), { ok: false, error }, String(given)));
    // parameters: flat, plain names, no control characters, an object
    assert.equal(sp("/apps/x", { "a b": "1" }).error, "a parameter name that is not plain");
    assert.equal(sp("/apps/x", { a: { b: 1 } }).error, "a parameter that is not flat");
    assert.equal(sp("/apps/x", { a: ["1"] }).error, "a parameter that is not flat");
    assert.equal(sp("/apps/x", { a: "1\n2" }).error, "a control character in a parameter");
    assert.equal(sp("/apps/x", ["a"]).error, "parameters that are not an object");
    assert.equal(sp("/apps/x?a%20b=1").error, "a parameter name that is not plain");
    const tooMany = {};
    for (let i = 0; i < 51; i++) tooMany["p" + i] = "1";
    assert.equal(sp("/apps/x", tooMany).error, "too many parameters");
});

test("commands and mentions: known / commands only, admin ones for an admin; @ at the caret and the inserted record chip", () => {
    assert.deepEqual(assist.parseCommand("/new"), { name: "new", arg: "" });
    assert.deepEqual(assist.parseCommand("  /tier Thorough "), { name: "tier", arg: "thorough" });
    assert.deepEqual(assist.parseCommand("/tier fastest"), { name: "tier", arg: "", error: "fast, balanced or thorough" });
    assert.deepEqual(assist.parseCommand("/skill order-entry check the totals"), { name: "skill", arg: "order-entry check the totals" });
    assert.deepEqual(assist.parseCommand("/skill"), { name: "skill", arg: "", error: "a skill name" });
    assert.deepEqual(assist.parseCommand("/help"), { name: "help", arg: "" });
    assert.equal(assist.parseCommand("/prompt"), null, "an admin command for a user who is not one");
    assert.deepEqual(assist.parseCommand("/prompt", { admin: true }), { name: "prompt", arg: "" });
    assert.deepEqual(assist.parseCommand("/usage", { admin: true }), { name: "usage", arg: "" });
    // not a command: a path, an unknown name, text
    assert.equal(assist.parseCommand("/apps/Orders"), null);
    assert.equal(assist.parseCommand("/unknown x"), null);
    assert.equal(assist.parseCommand("hello /new"), null);
    // @: at the start or after a space, no space in the query
    assert.deepEqual(assist.mentionAt("Look at @SO10", 13), { start: 8, end: 13, query: "SO10" });
    assert.deepEqual(assist.mentionAt("@jo"), { start: 0, end: 3, query: "jo" });
    assert.equal(assist.mentionAt("mail me at a@b.com"), null, "an @ in a word");
    assert.equal(assist.mentionAt("@john doe"), null, "a space after it ends the mention");
    assert.deepEqual(assist.mentionAt("@john doe", 5), { start: 0, end: 5, query: "john" });
    const mention = assist.mentionAt("Close @SO1 now", 10);
    assert.deepEqual(assist.insertMention("Close @SO1 now", mention, { title: "SO10023 [Acme|West]", recordEntity: "moqui.basic.Enumeration", recordId: "SO10023" }),
        { text: "Close [[record:moqui.basic.Enumeration:SO10023|SO10023 Acme West]]  now", caret: 67 });
    assert.deepEqual(assist.insertMention("@as", { start: 0, end: 3 }, { agentId: "assist", label: "Assist" }), { text: "@assist ", caret: 8 });
});

test("record chips: drawn only from the chip map (the user's own without a link), else their label; in Markdown a chip link", () => {
    const text = "See [[record:moqui.security.UserAccount:EX_JOHN|john.doe]] and [[record:Other:9]].";
    assert.deepEqual(assist.segments(text, null), [{ text: "See john.doe and 9." }]);
    const map = { "moqui.security.UserAccount:EX_JOHN": { label: "John Doe", url: "/qapps/system/Security/UserAccount/UserAccountDetail?userId=EX_JOHN" } };
    assert.deepEqual(assist.segments(text, map), [{ text: "See " },
        { chip: { entityName: "moqui.security.UserAccount", id: "EX_JOHN", label: "John Doe", url: "/qapps/system/Security/UserAccount/UserAccountDetail?userId=EX_JOHN" } },
        { text: " and 9." }]);
    assert.deepEqual(assist.segments(text, null, true).filter((segment) => segment.chip).map((segment) => [segment.chip.label, segment.chip.url]),
        [["john.doe", null], ["9", null]]);
    assert.equal(assist.chipsToMarkdown(text, map), 'See [John Doe](/qapps/system/Security/UserAccount/UserAccountDetail?userId=EX_JOHN "assist-chip") and 9.');
    const html = assist.renderMarkdown(marked, text, { chips: map });
    assert.match(html, /<a href="\/qapps\/system\/Security\/UserAccount\/UserAccountDetail\?userId=EX_JOHN" class="m-assist-chip" data-md-link>John Doe<\/a>/);
    assert.doesNotMatch(html, /record:/);
});

test("record chips sent live (answer.chips) join the reply's map, as a conversation read gives them", () => {
    const state = streaming();
    assist.apply(state, "R1", ev(1, "message.start", { messageId: "M1", role: "assistant" }), ctx);
    const chip = { label: "Order 100", url: "/apps/sales/Orders/OrderDetail?orderId=100" };
    assist.apply(state, "R1", ev(2, "answer.chips", { messageId: "M1", chips: { "mantle.order.OrderHeader:100": chip } }), ctx);
    assist.apply(state, "R1", ev(3, "answer.chips", { messageId: "M9", chips: { "x:1": chip } }), ctx);
    assist.apply(state, "R1", ev(4, "answer.chips", { messageId: "M1", chips: ["not a map"] }), ctx);
    const item = state.items.find((one) => one.messageId === "M1");
    assert.deepEqual(item.chips, { "mantle.order.OrderHeader:100": chip });
    assert.equal(state.items.filter((one) => one.messageId === "M9").length, 0, "no row is made for a message not in the thread");
});

test("the thread's Markdown: remote images as placeholders, links through safePath, external ones with their host, invented ones plain", () => {
    const html = assist.renderMarkdown(marked, [
        "![chart](https://evil.example.com/p.png) ![local](/images/logo.png) ![tracker](//evil.example.com/t.gif)",
        "![run](/apps/Orders/export.png) ![query](/images/logo.png?d=1) ![page](/qapps/Orders/OrderDetail)",
        "<img src=\"https://evil.example.com/raw.png\" srcset=\"https://evil.example.com/a.png 1x\"> <img src=\"data:image/png;base64,AAAA\" alt=\"inline\">",
        "<image src=\"https://evil.example.com/image.png\"> <svg><image href=\"https://evil.example.com/svg.png\"></image></svg> <a href=\"javascript:alert(1)\">raw</a>",
        "inline <b onclick=\"alert(1)\">bold</b> and <iframe src=\"https://evil.example.com/\"></iframe>",
        "[Orders](/qapps/Orders?status=open) [admin](/rest/s1/moqui) [up](/apps/../x) [docs](https://docs.example.org/page) [protocol](//cdn.example.org/x)",
        "[made up](/qapps/Orders/SO99999) [mail](mailto:a@b.com) [js](javascript:alert(1)) [rel](other/page) [anchor](#top)"
    ].join("\n\n"), { invented: ["/qapps/Orders/SO99999"] });
    // no image source of another host is left, nor a srcset
    assert.doesNotMatch(html, /src="https?:|src="\/\/|srcset="|src="data:/);
    assert.match(html, /<span class="m-assist-image" data-assist-image="evil.example.com">Image: chart \(evil.example.com\)<\/span>/);
    // raw HTML (an <img>, <image>, an SVG image, a script link, an event attribute, a frame) is never markup: it is shown as text
    assert.doesNotMatch(html, /<(img|image|svg|iframe|b)\b[^>]*(evil|onclick)|<a href="javascript|<a href="https:\/\/evil/i);
    assert.match(html, /&lt;image src=&quot;https:\/\/evil.example.com\/image.png&quot;&gt;/);
    assert.match(html, /&lt;a href=&quot;javascript:alert\(1\)&quot;&gt;raw&lt;\/a&gt;/);
    assert.match(html, /inline &lt;b onclick=/);
    assert.match(html, /<img src="\/images\/logo.png" alt="local">/);
    // a same-site image only of a static path (SEC-AI-03): a screen, a transition or a query would be a GET with the cookie
    assert.doesNotMatch(html, /src="\/(apps|qapps)|logo.png\?d=1"/);
    // an application path through the shell; a path that is not one, as text
    assert.match(html, /<a href="\/qapps\/Orders\?status=open" data-md-link>Orders<\/a>/);
    assert.doesNotMatch(html, /rest\/s1/);
    assert.match(html, / admin /);
    assert.doesNotMatch(html, /href="\/apps\/\.\./);
    // external: its host, a new tab
    assert.match(html, /<a href="https:\/\/docs.example.org\/page" title="docs.example.org" class="m-assist-external" target="_blank" rel="noopener noreferrer">docs<\/a>/);
    assert.doesNotMatch(html, /cdn.example.org/);
    // invented, mail, script, relative and anchor links are text
    assert.doesNotMatch(html.replace(/&lt;[\s\S]*?&gt;/g, ""), /SO99999|mailto|javascript|other\/page|#top/);
    assert.match(html, /made up/);
    // DOMPurify (in the browser) also takes out what is left of media and styles
    ["video", "audio", "source", "picture", "iframe", "style", "form"].forEach((tag) => assert.ok(assist.purifyOptions.FORBID_TAGS.indexOf(tag) >= 0, tag));
    ["style", "srcset", "poster"].forEach((attr) => assert.ok(assist.purifyOptions.FORBID_ATTR.indexOf(attr) >= 0, attr));
    assert.equal(assist.hostOf("https://A.Example.com:8443/x"), "a.example.com");
    assert.equal(assist.hostOf("/apps/x"), "");
});

test("an external link that carries data shows its whole address and asks before it opens (SEC-AI-04)", () => {
    const html = assist.renderMarkdown(marked, "[report](https://evil.example.com/c?d=the%20secret) [docs](https://docs.example.org/page)", {});
    assert.match(html, /<a href="https:\/\/evil.example.com\/c\?d=the%20secret" title="https:\/\/evil.example.com\/c\?d=the%20secret" class="m-assist-external m-assist-external-data"/);
    assert.match(html, /title="docs.example.org" class="m-assist-external" /);
    assert.ok(assist.externalCarries("https://evil.example.com/c?d=1"));
    assert.ok(assist.externalCarries("https://evil.example.com/#d=1"));
    assert.ok(assist.externalCarries("https://docs.example.org@evil.example.com/"));
    assert.ok(!assist.externalCarries("https://docs.example.org/page"));
    // the host is the one the browser goes to, not a user name before it
    assert.equal(assist.hostOf("https://docs.example.org@evil.example.com/x"), "evil.example.com");
    assert.equal(assist.hostOf("https://user:pass@evil.example.com:8443/"), "evil.example.com");
});

test("a canvas's write is confirmed with its path and values, and with the characters nobody sees where there are any", async () => {
    const before = moqui.webrootVue;
    const opened = [];
    const answer = { onOk: (then) => { then(); return answer; }, onCancel: () => answer, onDismiss: () => answer };
    moqui.webrootVue = { $q: { dialog: (options) => { opened.push(options.message); return answer; } } };
    try {
        const confirm = { method: "post", path: "/apps/x/save", transition: "save", parameters: { note: "Pay <b>" } };
        assert.equal(await assist.confirmCanvasWrite(confirm), true);
        assert.match(opened[0], /POST \/apps\/x\/save/);
        assert.match(opened[0], /Pay &lt;b&gt;/);
        assert.doesNotMatch(opened[0], /data-assist-canvas-confirm-hidden/);
        await assist.confirmCanvasWrite({ ...confirm, hidden: { count: 2, names: "zero width space" } });
        assert.match(opened[1], /data-assist-canvas-confirm-hidden>[^<]*2[^<]*: zero width space</);
    } finally { moqui.webrootVue = before; }
});

test("a canvas's Markdown is strict: no image of any kind, no external link, only checked app paths", () => {
    const html = assist.renderMarkdown(marked, [
        "![p](https://evil.example.com/p?d=secret) ![local](/apps/static/logo.png) [docs](https://evil.example.com/?d=x) [Orders](/qapps/Orders)",
    ].join("\n"), { strict: true });
    assert.doesNotMatch(html, /<img|evil.example.com\/\?d|href="https/);
    assert.match(html, /<span class="m-assist-image"[^>]*>Image: p \(evil.example.com\)<\/span>/);
    assert.match(html, /<span class="m-assist-image"[^>]*>Image: local<\/span>/);
    assert.match(html, /<a href="\/qapps\/Orders" data-md-link>Orders<\/a>/);
    assert.match(html, / docs /);
});

test("the event stream: SSE frames with their ids, comments and retry left out, the rest kept for more", () => {
    const text = "retry: 2000\n\n: ping\n\nid: 3\nevent: text.chunk\ndata: {\"seq\":3,\"type\":\"text.chunk\",\"payload\":{\"messageId\":\"M1\",\"text\":\"a\"}}\n\n" +
        "event: text.delta\ndata: {\"seq\":null,\"type\":\"text.delta\",\"payload\":{\"text\":\"b\"}}\r\n\r\nid: 4\nevent: part.done\ndata: {\"seq\":4";
    const parsed = assist.parseSse(text);
    assert.equal(parsed.events.length, 2);
    assert.deepEqual(parsed.events.map((frame) => [frame.id, frame.event]), [["3", "text.chunk"], [null, "text.delta"]]);
    assert.equal(parsed.rest, "id: 4\nevent: part.done\ndata: {\"seq\":4");
    assert.deepEqual(assist.frameEvent(parsed.events[0]), { seq: 3, type: "text.chunk", payload: { messageId: "M1", text: "a" } });
    assert.deepEqual(assist.frameEvent(parsed.events[1]), { seq: null, type: "text.delta", payload: { text: "b" } });
    assert.deepEqual(assist.frameEvent({ id: "7", event: "usage", data: "{\"type\":\"usage\",\"payload\":{}}" }), { seq: 7, type: "usage", payload: {} });
    assert.equal(assist.frameEvent({ id: "1", event: "x", data: "not json" }), null);
    assert.deepEqual(assist.parseSse("data: one\ndata: two\n\n").events[0].data, "one\ntwo");
});

test("what the components of the page show goes in the page state: plain values by name, at most 20, none of a place or a name kept from AI", () => {
    const shows = (state, place) => ({ state, $el: { isConnected: place !== "gone", place: place || "" } });
    const why = (el) => el.place;
    const kept = { aiOff: ["note"] };
    const state = assist.screenState([
        shows({ selected: 3, sheet: "Q3", open: true, ids: ["A", "B"], cells: { A1: 1 }, none: null, note: "x", accessToken: "t-1", long: "y".repeat(900) }),
        shows({ selected: 4 }), shows({ hidden: 1 }, "this screen, kept from AI"), shows({ old: 1 }, "gone"), { $el: {} }], why, kept);
    assert.deepEqual(Object.assign({}, state, { long: state.long.length }), { selected: "4", sheet: "Q3", open: "true", ids: "A,B", long: 200 });
    const many = Object.fromEntries(Array.from({ length: 30 }, (_, index) => ["n" + index, index]));
    assert.equal(Object.keys(assist.screenState([shows(many)], why, kept)).length, 20);
});

test("the page state of a turn: the screen context mapped to the contract, and the parameters a call posts", () => {
    const context = { path: "/qapps/system/Security/UserAccount", parameters: { username: "john", n: 2, bad: { x: 1 } },
        record: { entity: "moqui.security.UserAccount", id: "EX_JOHN", title: "john.doe" }, selection: { form: "UserList", ids: ["A", "B"] },
        filters: [{ form: "UserList", parameters: { username: "john" } }], forms: [{ name: "UserList", kind: "list", fields: ["username"], rows: 25 }] };
    assert.deepEqual(assist.pageState(context, { title: "User Accounts", forms: [{ domId: "F", values: { a: "1" }, dirty: ["a"] }], dialogs: ["D1"] }), {
        path: "/qapps/system/Security/UserAccount", parameters: { username: "john", n: "2" }, title: "User Accounts",
        forms: [{ domId: "F", values: { a: "1" }, dirty: ["a"] }], dialogs: ["D1"], record: { entityName: "moqui.security.UserAccount", id: "EX_JOHN", label: "john.doe" },
        selections: [{ form: "UserList", ids: ["A", "B"], total: 2 }], filters: [{ form: "UserList", values: { username: "john" } }],
        formInfo: [{ name: "UserList", kind: "list", fields: ["username"], rows: 25 }] });
    assert.deepEqual(assist.pageState({}, {}), { path: "", parameters: {}, forms: [], dialogs: [] });
    assert.deepEqual(assist.pageState({}, { state: { selected: "3" } }).state, { selected: "3" });
    // moqui.request posts a plain object as a form: an object or list goes as JSON text
    assert.deepEqual(assist.callParams({ text: "hi", state: { path: "/x" }, choices: ["A"], release: true, none: null, missing: undefined, n: 3 }),
        { text: "hi", state: "{\"path\":\"/x\"}", choices: "[\"A\"]", release: "true", n: "3" });
    // the hand-off's form: by name, with the section entry index, or by the transition it posts to
    const handoff = { form: "EditOrder", transition: "updateOrder" };
    assert.equal(assist.handoffMatches(handoff, { name: "EditOrder" }), true);
    assert.equal(assist.handoffMatches(handoff, { id: "EditOrder_2" }), true);
    assert.equal(assist.handoffMatches(handoff, { name: "Other", action: "/apps/Orders/EditOrder/updateOrder?x=1" }), true);
    assert.equal(assist.handoffMatches(handoff, { name: "EditOrderLines", action: "/apps/Orders/updateLines" }), false);
    // the tab's id is made once and kept
    const kept = {};
    const store = { getItem: (key) => (key in kept ? kept[key] : null), setItem: (key, value) => { kept[key] = value; } };
    const first = assist.clientIdOf(store);
    assert.match(first, /^tab-[a-z0-9]+$/);
    assert.equal(assist.clientIdOf(store), first);
    assert.match(assist.clientIdOf(null), /^tab-/);
    assert.equal(assist.isSecret("newPassword"), true);
    assert.equal(assist.isSecret("apiKey"), true);
    assert.equal(assist.isSecret("monkey"), true, "ends with key, as the server's rule");
    assert.equal(assist.isSecret("username"), false);
});

test("the agent's name: the user's own name for Assist from the bootstrap fills {name}; a settings answer renames it at once", () => {
    const state = assist.state;
    const before = { bootstrap: state.bootstrap, agentId: state.agentId, convo: state.convo };
    try {
        state.convo = assist.emptyState();
        state.bootstrap = { agents: [{ agentId: "assist", name: "Pip" }, { agentId: "books", name: "Bookkeeper" }] };
        state.agentId = "assist";
        assert.equal(assist.agentName(), "Pip");
        const labels = assist.namedLabels();
        assert.equal(labels.placeholder, "Ask Pip — / for commands, @ for records");
        assert.equal(labels.filled, "Pip filled");
        assert.equal(labels.settingsTitle, "Assist settings", "the feature keeps its name");
        assert.equal(assist.labels.placeholder.indexOf("{name}") >= 0, true, "the labels stay templates");
        // another agent picked is called by its own name
        state.agentId = "books";
        assert.equal(assist.namedLabels().askAssist, "Ask Bookkeeper");
        state.agentId = "assist";
        // the settings answer's name: set, then cleared back to the default
        assist.applyName({ value: "Max", default: "Assist" });
        assert.equal(assist.agentName(), "Max");
        assert.equal(state.bootstrap.agents[1].name, "Bookkeeper");
        assist.applyName({ value: null, default: "Assist" });
        assert.equal(assist.agentName(), "Assist");
        // before the bootstrap: "Assist"
        state.bootstrap = null;
        assert.equal(assist.agentName(), "Assist");
    } finally {
        Object.assign(state, before);
    }
});

test("Turns allowed: the General choice is posted as kind turns, Default as empty, and the bootstrap's maxSteps follows the answer", async () => {
    const state = assist.state;
    const before = { bootstrap: state.bootstrap, settings: state.settings, call: assist.call };
    const posted = [];
    try {
        state.bootstrap = { limits: { maxSteps: 100 } };
        state.settings = Object.assign({}, state.settings, { data: { agentId: "assist" }, turnsError: "" });
        assist.call = (op, params, method) => {
            posted.push([op, method, params.kind, params.value]);
            const value = params.value ? Number(params.value) : null;
            return Promise.resolve({ agentId: "assist", general: { turns: { value, default: 100, choices: [25, 50, 100, 200, 400], ceiling: 400 } } });
        };
        assert.equal(await assist.setTurns(200), true);
        assert.equal(state.bootstrap.limits.maxSteps, 200);
        assert.equal(await assist.setTurns(0), true);
        assert.equal(state.bootstrap.limits.maxSteps, 100, "Default goes back to the agent's");
        assert.deepEqual(posted, [["settings", "POST", "turns", "200"], ["settings", "POST", "turns", ""]]);
        assist.call = () => Promise.reject({ errors: "Turns allowed is at most 400." });
        assert.equal(await assist.setTurns(1000), false);
        assert.equal(state.settings.turnsError, "Turns allowed is at most 400.");
    } finally {
        assist.call = before.call;
        Object.assign(state, { bootstrap: before.bootstrap, settings: before.settings });
    }
});

// the server refuses one that wants a recent sign-in, and moqui.request asks for it and sends the call once more
test("a decision and Allow once ask for a recent sign-in the server wants; another call does not", async () => {
    const original = moqui.request;
    const sent = [];
    moqui.request = (url, options) => { sent.push([url.split("/").pop(), !!options.reauth]); return Promise.resolve({ json: {} }); };
    try {
        for (const name of ["decide", "allowOnce", "message"]) await assist.call(name, {}, "POST");
    } finally {
        moqui.request = original;
    }
    assert.deepEqual(sent, [["decide", true], ["allowOnce", true], ["message", false]]);
});

test("an Approve that acts in the page first: the terminal open opens the shell here and approves with its sessionId; a refusal shows and decides nothing", async () => {
    const approve = assist.components["m-assist-card"].methods.approve;
    const before = { decide: assist.decide, terminal: moqui.terminal };
    const decided = [];
    const opened = [];
    const args = { action: "open", profileName: "bash", directory: "/w/mr-moqui", title: "" };
    const vm = () => ({ card: { approvalId: "AP1", targetName: "terminal-open", arguments: args }, editing: false, customArgs: null, acting: false, actionError: "" });
    try {
        assist.decide = (card, decision, extra) => { decided.push([card.approvalId, decision, extra && extra.arguments]); return Promise.resolve(); };
        moqui.terminal = { open: (kind, options) => { opened.push([kind, options.profileName, options.directory]); return Promise.resolve("S9"); } };
        const card = vm();
        await approve.call(card);
        assert.deepEqual(opened, [["host", "bash", "/w/mr-moqui"]]);
        assert.deepEqual(decided, [["AP1", "approve", Object.assign({}, args, { sessionId: "S9" })]]);
        assert.equal(card.acting, false);
        // the terminal refuses it from here: the card says why, and nothing is decided
        decided.length = 0;
        moqui.terminal = { open: () => Promise.reject({ errors: "This terminal is not available here." }) };
        const refused = vm();
        await approve.call(refused);
        assert.deepEqual(decided, []);
        assert.equal(refused.actionError, "This terminal is not available here.");
        // a page with no terminal
        moqui.terminal = undefined;
        const none = vm();
        await approve.call(none);
        assert.deepEqual(decided, []);
        assert.equal(none.actionError, assist.labels.terminalUnavailable);
    } finally {
        assist.decide = before.decide;
        moqui.terminal = before.terminal;
    }
});

test("the shell's hooks: the palette's Ask row and record rows, the form answers, late registration, the components", () => {
    const sources = [{ group: "Records", label: "Records", prefix: null }];
    const input = { labels: { askAssist: "Ask Assist" }, ask: true, screens: [], actions: [], savedFinds: [],
        remote: [{ group: "Records", label: "Records", rows: [{ title: "SO10023", url: "/qapps/Orders/SO10023", recordEntity: "moqui.basic.Enumeration", recordId: "SO10023" },
            { title: "Plain", url: "/qapps/x" }] }] };
    const groups = palette.groups(palette.parse("close SO10023", sources), input);
    assert.deepEqual(groups.map((group) => group.key), ["source:Records", "ask"]);
    assert.deepEqual([groups[0].rows[0].recordEntity, groups[0].rows[0].recordId], ["moqui.basic.Enumeration", "SO10023"]);
    assert.equal(groups[0].rows[1].recordEntity, undefined);
    assert.deepEqual(groups[1].rows[0], { ask: true, text: "close SO10023", title: "Ask Assist ‘close SO10023’", icon: "sym_o_auto_awesome", index: 2 });
    // ? asks alone; no Ask without Assist or without text
    assert.deepEqual(palette.parse("? what is this", sources), { text: "what is this", mode: "ask", prefix: "?", groups: [] });
    assert.deepEqual(palette.groups(palette.parse("?what", sources), input).map((group) => group.key), ["ask"]);
    assert.deepEqual(palette.groups(palette.parse("close", sources), Object.assign({}, input, { ask: false })).map((group) => group.key), ["source:Records"]);
    assert.deepEqual(palette.groups(palette.parse("?", sources), input), []);
    // the Ask row names the agent as the user knows it ({name}: the user's own name for Assist)
    const named = palette.groups(palette.parse("?hello", sources), Object.assign({}, input, { labels: { askAssist: "Ask {name}" }, assistName: "Pip" }));
    assert.equal(named[0].rows[0].title, "Ask Pip ‘hello’");
    assert.equal(palette.groups(palette.parse("?hello", sources), Object.assign({}, input, { labels: { askAssist: "Ask {name}" } }))[0].rows[0].title, "Ask Assist ‘hello’");
    // moqui.onFormAnswer: once per answer of m-form, a refused one too; off takes it back
    const told = [];
    const off = moqui.onFormAnswer((answer) => told.push([answer.form.me, answer.ok, answer.json]));
    const comp = qvt.components["m-form"];
    const make = (me) => ({ me, staysAfter: comp.methods.staysAfter, $root: { setUrl() {}, hideContainer() {}, reloadContainer() {} }, submitHideId: null, submitReloadId: null, submitMessage: "Saved",
        mSubmitHide: null, fields: {}, focusRefused() {}, $emit() {} });
    const saved = make(1);
    const going = {};
    comp.methods.handleResponse.call(saved, { messageInfos: ["ok"] }, null, going);
    comp.methods.handleResponse.call(saved, { messageInfos: ["again"] }, null, going);
    comp.methods.handleResponse.call(make(2), { validationErrors: [{ field: "x", message: "bad" }] });
    moqui.formAnswered(make(3), { ok: false, json: { errors: "refused" }, status: 400 });
    off();
    comp.methods.handleResponse.call(make(4), {});
    assert.deepEqual(told, [[1, true, { messageInfos: ["ok"] }], [2, false, { validationErrors: [{ field: "x", message: "bad" }] }], [3, false, { errors: "refused" }]]);
    // qvt.registerLate: kept for the start, and on the running application at once
    const late = { template: "<div>late</div>" };
    qvt.registerLate("m-late-test", late);
    assert.equal(qvt.components["m-late-test"], late);
    const registered = [];
    qvt.app = { component: (name, def) => registered.push([name, def]) };
    qvt.registerLate("m-late-test-2", { template: "<div>later</div>" });
    assert.deepEqual(registered.map((entry) => entry[0]), ["m-late-test-2"]);
    qvt.app = null;
    // the components compile, WebrootVue.qvt.js registered them before the shell, and the shell has the button and the drawer
    Object.keys(assist.components).forEach((name) => {
        assert.equal(qvt.components[name], assist.components[name], name);
        const errors = [];
        compiler.compile(assist.components[name].template, { mode: "function", onError: (err) => errors.push(err.message) });
        assert.deepEqual(errors, [], name);
    });
    const shell = qvt.components["m-qapps-root"].template;
    assert.match(shell, /<m-assist-button v-if="assistOn && !handheld"><\/m-assist-button>\n {4}<\/q-toolbar><\/q-header>/);
    assert.match(shell, /<m-shell-assist v-if="assistOn"><\/m-shell-assist>/);
    // the stable ids and data attributes the browser smoke drives; the drawer holds the body (m-assist-body) in a teleport that
    // moves it into a float while undocked (plans/archive/Terminal-Fancy.md §10.5), and the body has the mark that
    // keeps it out of reach
    const drawer = assist.components["m-shell-assist"].template + assist.components["m-assist-body"].template + assist.components["m-assist-composer"].template +
        assist.components["m-assist-card"].template;
    assert.match(assist.components["m-shell-assist"].template, /<q-drawer [^>]* id="m-assist-drawer" data-assist-drawer><teleport :to="floatTarget \|\| 'body'" :disabled="!floatTarget"><m-assist-body v-if="s.mounted" :floated="!!floatTarget"><\/m-assist-body><\/teleport><\/q-drawer>/);
    assert.match(assist.components["m-assist-body"].template, /^<div class="m-assist-body column no-wrap fit" [^>]*data-assist-self="assist"/);
    ["m-assist-drawer", "m-assist-undock", "m-assist-close", "m-assist-send", "m-assist-stop", "m-assist-follow-here", "m-assist-history", "m-assist-tasks"].forEach((id) =>
        assert.match(drawer, new RegExp('id="' + id + '"'), id));
    // the composer's id is the textarea's own (q-input puts its for on the native control), so focus and the smoke reach it
    assert.match(drawer, /for="m-assist-input"/);
    // persistent: an overlay q-drawer would close itself on every navigation of the shell and on Esc
    assert.match(drawer, /<q-drawer v-model="open" side="right" bordered persistent /);
    ["approve", "edit", "reject", "reject-send", "preview", "skip", "answer"].forEach((action) => assert.match(drawer, new RegExp('data-assist-action="' + action + '"'), action));
});

// ---- 13.14: attachments, dictation, queued messages, prompts, the meter, response actions, text actions, memory ----

test("attachments: checked against the limits (count, size, type patterns) before upload; the turn posts their ids as JSON text", () => {
    const limits = { maxAttachmentBytes: 1000, maxAttachments: 2, attachmentTypes: ["text/*", "application/pdf", "image/png"] };
    assert.equal(assist.typeMatches("text/csv", limits.attachmentTypes), true, "type/* takes any subtype");
    assert.equal(assist.typeMatches("text/plain; charset=utf-8", limits.attachmentTypes), true);
    assert.equal(assist.typeMatches("image/png", limits.attachmentTypes), true);
    assert.equal(assist.typeMatches("image/jpeg", limits.attachmentTypes), false);
    assert.equal(assist.typeMatches("application/x-msdownload", limits.attachmentTypes), false);
    assert.equal(assist.typeMatches("textual/csv", ["text/*"]), false, "the pattern is the whole type before the slash");
    assert.equal(assist.typeMatches("", ["*/*"]), false);
    // a type the browser leaves empty comes from the extension of a text kind
    assert.equal(assist.fileType({ name: "notes.md", type: "" }), "text/markdown");
    assert.equal(assist.fileType({ name: "tool.exe", type: "" }), "application/octet-stream");
    assert.equal(assist.attachmentProblem({ name: "a.csv", type: "text/csv", size: 900 }, [], limits), null);
    assert.equal(assist.attachmentProblem({ name: "big.csv", type: "text/csv", size: 1001 }, [], limits).code, "size");
    assert.equal(assist.attachmentProblem({ name: "p.jpg", type: "image/jpeg", size: 10 }, [], limits).code, "type");
    assert.match(assist.attachmentProblem({ name: "p.jpg", type: "image/jpeg", size: 10 }, [], limits).text, /p\.jpg/);
    const two = [{ status: "ready" }, { status: "uploading" }];
    assert.equal(assist.attachmentProblem({ name: "c.txt", type: "text/plain", size: 1 }, two, limits).code, "count");
    assert.equal(assist.attachmentProblem({ name: "c.txt", type: "text/plain", size: 1 }, [{ status: "ready" }, { status: "failed" }], limits), null, "a failed one does not count");
    assert.equal(assist.attachmentProblem({ name: "c.txt", type: "text/plain", size: 1 }, [], {}), null, "the defaults when bootstrap has none");
    assert.deepEqual([assist.sizeText(980), assist.sizeText(12340), assist.sizeText(3565158)], ["980 B", "12 KB", "3.4 MB"]);
    // the turn: only uploaded files, as ids; none, no parameter; the agent only for a new conversation
    const params = assist.turnParams({ text: "Read this", clientMessageId: "m-1", clientId: "tab-a", conversationId: null, contextVersion: 3, state: { path: "/x" },
        agentId: "assist", tier: "fast", attachments: [{ attachmentId: "100123", status: "ready" }, { attachmentId: null, status: "uploading" }, "100124"] });
    assert.deepEqual(params.attachments, ["100123", "100124"]);
    assert.deepEqual(assist.callParams(params), { text: "Read this", clientMessageId: "m-1", clientId: "tab-a", contextVersion: "3", state: "{\"path\":\"/x\"}",
        agentId: "assist", tier: "fast", attachments: "[\"100123\",\"100124\"]" });
    const again = assist.turnParams({ text: "More", clientMessageId: "m-2", clientId: "tab-a", conversationId: "C1", contextVersion: 3, agentId: "assist", attachments: [] });
    assert.equal("attachments" in again, false);
    assert.equal("agentId" in again, false);
    // the message shows its files at once, and the conversation's file parts as chips that download
    const state = assist.emptyState();
    assist.addOutgoing(state, "m-1", "Read this", [{ attachmentId: "100123", fileName: "notes.csv", mediaType: "text/csv", size: 12340 }]);
    assert.deepEqual(state.items[0].attachmentIds, ["100123"]);
    let row = assist.threadRows(state)[0];
    assert.equal(row.text, "Read this", "a file part is not text");
    assert.deepEqual(row.files.map((file) => file.fileName), ["notes.csv"]);
    assist.snapshot(state, { conversation: { conversationId: "C1" }, items: [{ messageId: "U1", role: "user", clientMessageId: "m-1", parts: [
        { part: 1, kind: "text", text: "Read this" }, { part: 2, kind: "file", attachmentId: "100123", ref: "F100123", fileName: "notes.csv", mediaType: "text/csv", size: 12340 }] }] }, ctx);
    row = assist.threadRows(state)[0];
    assert.deepEqual([row.key, row.files[0].attachmentId, row.files[0].ref], ["U1", "100123", "F100123"]);
});

test("dictation: this device's model first, then the server's transcription, the browser's speech API only when the admin allows it and there is none", () => {
    const both = { mediaRecorder: true, speech: true };
    assert.equal(assist.dictationMode({ transcribe: true, browserDictation: true }, both), "transcribe");
    assert.equal(assist.dictationMode({ transcribe: false, browserDictation: true }, both), "browser");
    assert.equal(assist.dictationMode({ transcribe: false, browserDictation: false }, both), null);
    assert.equal(assist.dictationMode({ transcribe: true }, { mediaRecorder: false, speech: true }), null, "with a model, never the browser's API");
    assert.equal(assist.dictationMode({ browserDictation: true }, { speech: false }), null);
    assert.equal(assist.dictationMode(null, both), null);
    // plans/archive/Machine-Learning.md §2.10: the device's own model first, then the server's, then the browser's where allowed
    assert.equal(assist.dictationMode({ transcribe: true, browserDictation: true }, Object.assign({ device: true }, both)), "device");
    assert.equal(assist.dictationMode({}, { device: true, mediaRecorder: true }), "device", "no model on the server");
    assert.equal(assist.dictationMode({ transcribe: true }, { device: true, mediaRecorder: false }), null, "no recorder, no device dictation");
    assert.equal(assist.insertDictation("", " open orders "), "open orders");
    assert.equal(assist.insertDictation("Show", "open orders"), "Show open orders");
    assert.equal(assist.insertDictation("Show ", "open orders"), "Show open orders");
    assert.equal(assist.insertDictation("Show", ""), "Show");
});

// plans/archive/Machine-Learning.md §2.10: a model downloaded in the shell's Speech dialog serves the drawer's next dictation, and a
// failure there does not turn the device off for good
test("dictation: the drawer asks the device again for its model, at most every few seconds", async () => {
    const saved = { state: assist.state, at: assist.deviceCheckedAt, speech: moqui.speech };
    let present = false;
    let asked = 0;
    try {
        assist.state = Object.assign({}, saved.state, { deviceDictation: undefined });
        assist.deviceCheckedAt = 0;
        moqui.speech = { onDevice: () => true, models: () => { asked++; return Promise.resolve({ built: true, models: [] }); },
            how: () => Promise.resolve(present ? "device" : "server") };
        assert.equal(await assist.checkDeviceDictation(), false);
        present = true;
        assert.equal(await assist.checkDeviceDictation(), false, "not asked again so soon");
        assist.deviceCheckedAt -= 60000;
        assert.equal(await assist.checkDeviceDictation(), true, "the download is seen");
        assert.equal(assist.state.deviceDictation, true);
        assert.equal(asked, 2);
        moqui.speech = { onDevice: () => false };
        assert.equal(await assist.checkDeviceDictation(), false, "no speech on this device: never asked");
    } finally {
        assist.state = saved.state;
        assist.deviceCheckedAt = saved.at;
        moqui.speech = saved.speech;
    }
});

test("a dictation for the server is sent as the WAV moqui.speech makes of it, and a silent one is not sent", async () => {
    const saved = { state: assist.state, speech: moqui.speech, send: assist.sendDictation, limits: assist.limits };
    const sent = [];
    try {
        assist.state = Object.assign({}, saved.state, { dictation: { busy: false }, error: null });
        assist.limits = () => ({ maxAudioBytes: 1000 });
        assist.sendDictation = (blob, type) => { sent.push([blob, type]); return Promise.resolve(); };
        const wav = new Blob(["RIFF"], { type: "audio/wav" });
        let given = null;
        moqui.speech = { prepare: (blob, max) => { given = [blob, max]; return Promise.resolve(wav); } };
        const recorded = new Blob(["webm"], { type: "audio/webm" });
        await assist.transcribe(recorded, "audio/webm");
        assert.deepEqual(given, [recorded, 1000], "the recording and the upload's limit");
        assert.deepEqual(sent, [[wav, "audio/wav"]]);
        moqui.speech = { prepare: () => Promise.reject(Object.assign(new Error("Nothing was heard"), { silent: "quiet" })) };
        await assist.transcribe(recorded, "audio/webm");
        assert.equal(sent.length, 1, "a silent recording is not sent");
        assert.equal(assist.state.error, "The dictation did not work: Nothing was heard");
        assert.equal(assist.state.dictation.busy, false);
        moqui.speech = undefined;
        await assist.transcribe(recorded, "audio/webm");
        assert.deepEqual(sent[1], [recorded, "audio/webm"], "without moqui.speech the recording goes as it is");
    } finally {
        assist.state = saved.state;
        moqui.speech = saved.speech;
        assist.sendDictation = saved.send;
        assist.limits = saved.limits;
    }
});

test("listening for the name: a turn not addressed is dropped, the name alone waits for the request, the answer is read, then a follow-up needs no name", async () => {
    const saved = { state: assist.state, speech: moqui.speech, send: assist.send, openDrawer: assist.openDrawer, shown: assist.shown,
        threadRows: assist.threadRows, language: assist.language };
    const sent = [];
    const spoken = [];
    let opened = 0;
    let onTurn = null;
    let stopped = 0;
    const heard = [];
    try {
        assist.state = Object.assign({}, saved.state, { listen: { on: false, state: "off", followUntil: 0 }, deviceDictation: true,
            dictation: { recording: false, busy: false }, error: "",
            bootstrap: { agents: [{ agentId: "assist", name: "Pip" }], features: {} } });
        assist.send = (text) => { sent.push(text); return Promise.resolve(null); };
        assist.openDrawer = () => { opened += 1; };
        assist.shown = () => opened > 0;
        assist.language = () => "en-US";
        moqui.speech = {
            hear: (options) => { onTurn = options.onTurn; return Promise.resolve({ stop: () => { stopped += 1; } }); },
            transcribeSamples: (samples, options) => Promise.resolve(heard.shift()),
            addressed: (text, name) => {
                const m = new RegExp("^(?:hey\\s+)?" + name + "\\b[,.:]?\\s*", "i").exec(text);
                return m ? text.slice(m[0].length) : null;
            },
            speak: (text) => { spoken.push(text); return { done: Promise.resolve() }; }
        };
        assert.equal(assist.listenAvailable(), true, "this device transcribes");
        assert.equal(assist.wakeName(), "Pip", "the user's name for Assist");
        assert.equal(await assist.startListening(), true);
        assert.deepEqual([assist.state.listen.on, assist.state.listen.state], [true, "waiting"]);
        const turn = async (text) => { heard.push(text); await onTurn(new Float32Array(16000)); };
        // not addressed: dropped, never sent, the drawer not opened
        await turn("the weather is nice today");
        assert.deepEqual([sent, opened, assist.state.listen.state], [[], 0, "waiting"]);
        // the name alone: the drawer opens and the next words are the request, without the name
        await turn("Hey Pip");
        assert.deepEqual([opened, assist.state.listen.state], [1, "following"]);
        await turn("show me today's orders");
        assert.deepEqual(sent, ["show me today's orders"]);
        // the run ends: its answer is read aloud, then a follow-up needs no name
        assist.threadRows = () => [{ kind: "user", text: "show me today's orders" }, { kind: "text", runId: "R9", text: "**Three** orders ship today." }];
        assist.answered("R9");
        assert.deepEqual(spoken, ["Three orders ship today."], "read as plain text");
        await new Promise((resolve) => setTimeout(resolve, 0));
        assert.equal(assist.state.listen.state, "following");
        await turn("and tomorrow?");
        assert.deepEqual(sent, ["show me today's orders", "and tomorrow?"]);
        // a request with the name is sent at once, the name taken off
        await turn("Pip, open the Acme account");
        assert.equal(sent[2], "open the Acme account");
        assist.threadRows = () => [{ kind: "text", runId: "R10", text: "Acme is open." }, { kind: "text", runId: "R11", text: "Typed, not heard." }];
        assist.answered("R10");
        assert.deepEqual(spoken.slice(1), ["Acme is open."]);
        // a run not asked by voice (one typed meanwhile) is not read
        assist.answered("R11");
        assert.equal(spoken.length, 2);
        // the name heard before the turn ends: shown at once; a turn whose start is not the name shows nothing new
        await new Promise((resolve) => setTimeout(resolve, 0));
        assist.state.listen.state = "waiting";
        assist.state.listen.followUntil = 0;
        assist.heardSpeech();
        heard.push("Pip, show me the");
        await assist.heardSoFar(new Float32Array(16000));
        assert.equal(assist.state.listen.state, "named");
        assist.heardNothing();
        assert.equal(assist.state.listen.state, "waiting", "a cough after all");
        assist.heardSpeech();
        heard.push("the weather is");
        await assist.heardSoFar(new Float32Array(16000));
        assert.equal(assist.state.listen.state, "waiting");
        // a result that comes after its turn ended changes nothing
        assist.heardSpeech();
        heard.push("Pip, late");
        const late = assist.heardSoFar(new Float32Array(16000));
        assist.heardSpeech();
        await late;
        assert.equal(assist.state.listen.state, "waiting");
        // in the follow-up window speech shows at once, and the turn is the request however long it went on
        assist.followUp();
        assist.heardSpeech();
        assert.equal(assist.state.listen.state, "hearing");
        assist.state.listen.followUntil = Date.now() - 1;
        await turn("and the next day?");
        assert.equal(sent[sent.length - 1], "and the next day?");
        assist.stopListening();
        assert.deepEqual([stopped, assist.state.listen.on, assist.state.listen.state], [1, false, "off"]);
        // without this device's speech to text there is no listening
        assist.state.deviceDictation = false;
        assert.equal(assist.listenAvailable(), false);
    } finally {
        clearTimeout(assist.followTimer);
        Object.assign(assist, { state: saved.state, send: saved.send, openDrawer: saved.openDrawer, shown: saved.shown,
            threadRows: saved.threadRows, language: saved.language });
        moqui.speech = saved.speech;
        assist.listenAnswer = null;
    }
});

test("reading an answer aloud: its markdown as sentences, without code, images, links' targets or marks", () => {
    assert.equal(assist.speakableText("## Orders\n\nYou have **3 open** orders, see [the list](/apps/x).\n\n```js\nconst a = 1;\n```\n" +
        "- First _one_\n- snake_case_name\n\n---\n![chart](/x.png)\n1. Done"), "Orders. You have 3 open orders, see the list. First one. snake_case_name. Done.");
    assert.equal(assist.speakableText(null), "");
});

test("queued messages: Edit and Cancel post queued; the answer changes the row's text or removes it", () => {
    assert.deepEqual(assist.queuedParams("IN2", "edit", "Also that"), { inputId: "IN2", op: "edit", text: "Also that" });
    assert.deepEqual(assist.queuedParams(7, "cancel", "ignored"), { inputId: "7", op: "cancel" });
    const state = streaming();
    assist.snapshot(state, { conversation: { conversationId: "C1" }, activeRun: { runId: "R1", state: "TASK_STATE_WORKING", lastEventSeq: 0 },
        pending: { queued: [{ inputId: "IN2", clientMessageId: "m-2", text: "Also this" }, { inputId: "IN3", clientMessageId: "m-3", text: "And this" }] } }, ctx);
    assert.deepEqual(assist.threadRows(state).filter((row) => row.kind === "queued").map((row) => row.inputId), ["IN2", "IN3"]);
    assist.queuedAnswered(state, "IN2", { inputId: "IN2", status: "queued", text: "Also that" });
    assist.queuedAnswered(state, "IN3", { inputId: "IN3", status: "canceled" });
    assert.deepEqual(assist.threadRows(state).filter((row) => row.kind === "queued").map((row) => row.inputId + ":" + row.text), ["IN2:Also that"]);
    assist.queuedAnswered(state, "IN9", { status: "canceled" });
    assert.equal(state.queued.length, 1, "an input it does not know changes nothing");
});

test("suggested prompts: the page's parameters, and a chip that sends at once or fills the composer", () => {
    const context = { path: "/apps/system/Security/UserAccount/UserAccountDetail", record: { entity: "moqui.security.UserAccount", id: "EX_JOHN" } };
    const params = assist.promptParams(context, "assist");
    assert.deepEqual(params, { path: "/apps/system/Security/UserAccount/UserAccountDetail", entityName: "moqui.security.UserAccount", recordId: "EX_JOHN", agentId: "assist" });
    assert.deepEqual(assist.promptParams({ path: "/apps/x" }), { path: "/apps/x" });
    assert.notEqual(assist.promptKey(params), assist.promptKey(assist.promptParams({ path: context.path }, "assist")), "another record asks again");
    assert.deepEqual(assist.promptChoice({ label: "Summarize", text: "Summarize this account", send: true }, "draft"), { send: true, text: "Summarize this account" });
    assert.deepEqual(assist.promptChoice({ label: "Create a user", text: "@create-user-account ", send: false }, ""), { send: false, draft: "@create-user-account " },
        "a skill's chip keeps its space for the rest of the request");
    assert.deepEqual(assist.promptChoice({ text: "for John", send: false }, "Disable the login "), { send: false, draft: "Disable the login for John" });
    assert.deepEqual(assist.promptChoice({ label: "Only a label", send: false }, ""), { send: false, draft: "Only a label" });
});

test("the context meter: the percent of the budget, amber from 80%, the tooltip with tokens and model; none before a model call", () => {
    assert.equal(assist.contextMeter(null), null);
    assert.equal(assist.contextMeter({}), null);
    const meter = assist.contextMeter({ usedTokens: 18200, windowTokens: 32768, budgetTokens: 27800, percent: 65, compactAt: 23630, modelId: "local-qwen", estimated: false });
    assert.deepEqual([meter.percent, meter.value, meter.level], [65, 65, "normal"]);
    assert.match(meter.tooltip, /18,?200 \/ 27,?800 tokens \(65%\) · local-qwen$/);
    assert.equal(assist.contextMeter({ usedTokens: 100, budgetTokens: 1000, percent: 79 }).level, "normal");
    assert.equal(assist.contextMeter({ usedTokens: 100, budgetTokens: 1000, percent: 80 }).level, "warning");
    const over = assist.contextMeter({ usedTokens: 1100, budgetTokens: 1000, estimated: true });
    assert.deepEqual([over.percent, over.value, over.level], [110, 100, "warning"], "the percent from the tokens when the server gives none");
    assert.match(over.tooltip, /estimated$/);
    // a model whose window is less than the agent needs is amber however little is used, and the tooltip says so
    const short = assist.contextMeter({ usedTokens: 100, budgetTokens: 23800, percent: 1, windowTokens: 32768, agentWindowTokens: 131072, short: true });
    assert.deepEqual([short.level, short.short], ["warning", true]);
    assert.match(short.tooltip, /less than the 131,?072 tokens this assistant needs$/);
    // the conversation's context and memory gates come with GET conversation
    const state = assist.emptyState();
    assist.snapshot(state, { conversation: { conversationId: "C1", context: { usedTokens: 1, budgetTokens: 10, percent: 10 }, memoryCreate: false },
        memory: { preference: true, conversation: false, effective: false } }, ctx);
    assert.equal(state.context.percent, 10);
    assert.deepEqual(state.memory, { preference: true, conversation: false, effective: false });
    assist.snapshot(state, { conversation: { conversationId: "C1", context: null } }, ctx);
    assert.equal(state.context, null);
});

test("response actions: the download always, an app's only with a url and, when it needs one, a record; its URL for the quick-create frame", () => {
    const actions = [{ key: "download", label: "Download as Markdown", icon: "sym_o_download", builtin: true },
        { key: "app:send-message", label: "Send as message", icon: "sym_o_send", url: "/qapps/mail/MailCompose", textParameter: "body", requiresRecord: true, source: "app" },
        { key: "app:note", label: "Log as note", url: "/qapps/notes/Add", textParameter: "noteText" },
        { key: "app:none", label: "No url" }, { key: "other", builtin: true }, null];
    const record = { entity: "moqui.test.Party", id: "CUST1", title: "Acme" };
    assert.deepEqual(assist.responseActionsFor(actions, record).map((action) => action.key), ["download", "app:send-message", "app:note"]);
    assert.deepEqual(assist.responseActionsFor(actions, null).map((action) => action.key), ["download", "app:note"], "requiresRecord hidden without a record");
    const out = assist.responseActionUrl(actions[1], "Line one\nLine & two", record, { linkBase: "/qapps" });
    assert.equal(out.ok, true);
    // the answer's text is never in the URL (access logs): it is handed to the frame's form field
    assert.equal(out.url, "/qapps/mail/MailCompose?entityName=moqui.test.Party&recordId=CUST1");
    assert.deepEqual([out.field, out.text], ["body", "Line one\nLine & two"]);
    const note = assist.responseActionUrl(actions[2], "y".repeat(7000), null);
    assert.equal(note.url, "/qapps/notes/Add");
    assert.equal(note.text.length, 7000, "whole, as it does not go in a URL");
    assert.equal(assist.responseActionUrl({ url: "https://evil.example/x", textParameter: "body" }, "x", null).ok, false);
    assert.equal(assist.responseActionUrl({ url: "/qapps/a", textParameter: "bad name" }, "x", null).ok, false);
    // the frame's form that has the field takes the text; a form outside the frame never does
    const frame = { contains: (el) => el === "in" };
    const forms = [{ el: "out", fields: ["noteText"] }, { el: "in", fields: ["other"] }, { el: "in", fields: ["noteText", "x"] }];
    assert.equal(assist.responseTextTarget(forms, "noteText", frame).form, forms[2]);
    assert.equal(assist.responseTextTarget(forms.slice(0, 2), "noteText", frame), null);
    assert.equal(assist.responseTextTarget(forms, "", frame), null);
    const file = assist.markdownFile("# Orders\n\n- one", "Open orders: today!", new Date(2026, 9, 22, 9, 5));
    assert.deepEqual(file, { fileName: "assist-open-orders-today-20261022-0905.md", type: "text/markdown;charset=utf-8", content: "# Orders\n\n- one\n" });
    assert.equal(assist.markdownFile("x", "", new Date(2026, 0, 2, 3, 4)).fileName, "assist-answer-20260102-0304.md");
});

test("inline text actions: the parameters, a proposal as escaped HTML, replace the selection or the field, insert below, never over changed text", () => {
    assert.deepEqual(assist.textActionList().map((item) => item.key), ["rewrite", "shorten", "translate", "grammar"]);
    assert.deepEqual(assist.textActionParams("shorten", "Some long text", { field: "Description", language: "fr" }),
        { ok: true, params: { action: "shorten", text: "Some long text", field: "Description" } }, "a language only for translate");
    assert.deepEqual(assist.textActionParams("translate", "Hola", { language: "en" }).params, { action: "translate", text: "Hola", language: "en" });
    assert.equal(assist.textActionParams("summon", "x").ok, false);
    assert.equal(assist.textActionParams("rewrite", "  \n ").ok, false);
    assert.deepEqual(assist.textActionParams("rewrite", "abcdef", { maxChars: 5 }), { ok: false, error: "At most 5 characters" });
    // the proposal never brings markup
    assert.equal(assist.proposalHtml("<b>Hi</b> & bye", true), "&lt;b&gt;Hi&lt;/b&gt; &amp; bye");
    assert.equal(assist.proposalHtml("One\nline two\n\nPara two", false), "<p>One<br>line two</p><p>Para two</p>");
    assert.equal(assist.proposalHtml("One\n\nTwo", true), "<p>One</p><p>Two</p>", "several paragraphs stay paragraphs");
    assert.equal(assist.proposalHtml("  "), "");
    // the editor: the selection replaced while it still holds the text sent, else below it
    const selected = { selected: true, from: 5, to: 15, text: "teh quick" };
    assert.deepEqual(assist.proposalEdit(selected, "the <quick> & co", "replace", "teh quick"), { kind: "range", from: 5, to: 15, content: { type: "text", text: "the <quick> & co" } },
        "one line is a text node: Tiptap inserts a plain string as it is");
    assert.deepEqual(assist.proposalEdit(selected, "the\nquick", "replace", "teh quick"), { kind: "range", from: 5, to: 15, content: "the<br>quick" });
    assert.deepEqual(assist.proposalEdit(selected, "the quick", "insert", "teh quick"), { kind: "after", pos: 15, content: "<p>the quick</p>" });
    assert.deepEqual(assist.proposalEdit(selected, "the quick", "replace", "something else"), { kind: "end", content: "<p>the quick</p>" }, "a changed selection is not overwritten");
    const whole = { selected: false, from: 1, to: 1, text: "All of it" };
    assert.deepEqual(assist.proposalEdit(whole, "All of it, <b>better</b>", "replace", null), { kind: "all", content: "<p>All of it, &lt;b&gt;better&lt;/b&gt;</p>" });
    assert.deepEqual(assist.proposalEdit(whole, "More", "insert", null), { kind: "end", content: "<p>More</p>" });
    // plain text (the plain-text toggle)
    const text = "First line teh end\nSecond line";
    const sel = { selected: true, from: 11, to: 18, text: "teh end" };
    assert.equal(assist.applyTextProposal(text, sel, "the end", "replace"), "First line the end\nSecond line");
    assert.equal(assist.applyTextProposal(text, sel, "the end", "insert"), "First line teh end\n\nthe end\n\nSecond line", "below the line the selection ends in");
    assert.equal(assist.applyTextProposal("Changed now", sel, "the end", "replace"), "Changed now\n\nthe end", "a changed selection is not overwritten");
    assert.equal(assist.applyTextProposal("Old text", { selected: false, from: 0, to: 0, text: "Old text" }, " New text ", "replace"), "New text");
    assert.equal(assist.applyTextProposal("Old text", { selected: false, from: 0, to: 0, text: "Old text" }, "New text", "insert"), "Old text\n\nNew text");
    assert.equal(assist.applyTextProposal("", { selected: false }, "New", "insert"), "New");
});

test("memory: the gate's parameters (always, this conversation, cleared) and the other ops; the gates as the server answers them", () => {
    assert.deepEqual(assist.memorySettingParams(false, "always", "C1"), { op: "setting", scope: "always", create: "false" });
    assert.deepEqual(assist.memorySettingParams(true, "conversation", "C1"), { op: "setting", scope: "conversation", conversationId: "C1", create: "true" });
    const clear = assist.memorySettingParams(null, "conversation", "C1");
    assert.deepEqual(assist.callParams(clear), { op: "setting", scope: "conversation", conversationId: "C1", create: "" }, "an empty create clears the override");
    assert.deepEqual(assist.memoryParams("add", { text: "  I work in Denver  ", days: "" }), { op: "add", text: "I work in Denver", days: null });
    assert.deepEqual(assist.memoryParams("add", { text: "x".repeat(250), days: "7" }), { op: "add", text: "x".repeat(200), days: 7 });
    assert.deepEqual(assist.memoryParams("edit", { memoryId: 5, text: "y", days: 0 }), { op: "edit", memoryId: "5", text: "y", days: 1 });
    assert.deepEqual(assist.memoryParams("forget", { memoryId: "M1" }), { op: "forget", memoryId: "M1" });
    assert.deepEqual(assist.memoryParams("lessonDelete", { lessonId: "L1" }), { op: "lessonDelete", lessonId: "L1" });
    assert.equal(assist.memoryParams("drop", {}), null);
    assert.deepEqual(assist.memoryOf({ preference: true, conversation: null, effective: true }), { preference: true, conversation: null, effective: true });
    assert.deepEqual(assist.memoryOf({ preference: true, conversation: false }), { preference: true, conversation: false, effective: false });
    assert.deepEqual(assist.memoryOf(null), { preference: true, conversation: null, effective: true });
});

test("the 13.14 features follow bootstrap and go away on a 501 or 404; their hooks are in the templates, the text actions in m-rich-text", () => {
    const s = assist.state;
    const before = { available: s.available, bootstrap: s.bootstrap, off: s.off };
    try {
        s.available = true;
        s.bootstrap = { features: { textActions: true, attachments: true, saveSkill: false } };
        s.off = {};
        assert.equal(assist.textActionsOn(), true);
        assert.equal(assist.featureOn("saveSkill"), false);
        assert.equal(assist.turnOff("textActions", { status: 500 }), false, "a failure is not a missing call");
        assert.equal(assist.textActionsOn(), true);
        assert.equal(assist.turnOff("textActions", { status: 501 }), true);
        assert.equal(assist.textActionsOn(), false);
        assert.equal(assist.featureOn("attachments"), true);
        s.available = false;
        assert.equal(assist.featureOn("attachments"), false);
    } finally { Object.assign(s, before); }
    const thread = assist.components["m-assist-thread"].template;
    const composer = assist.components["m-assist-composer"].template;
    const shell = assist.components["m-assist-body"].template;
    const panes = assist.components["m-assist-memory"].template + assist.components["m-assist-skills"].template + assist.components["m-assist-skill-editor"].template;
    ["m-assist-attach", "m-assist-file", "m-assist-dictate", "m-assist-attachments", "m-assist-prompts"].forEach((id) => assert.match(composer, new RegExp('id="' + id + '"'), id));
    ["m-assist-context", "m-assist-remember-toggle", "m-assist-memory", "m-assist-skills"].forEach((id) => assert.match(shell, new RegExp('id="' + id + '"'), id));
    ["m-assist-memory-pane", "m-assist-memory-create", "m-assist-memory-scope", "m-assist-skills-pane", "m-assist-skill-editor", "m-assist-skill-save"].forEach((id) =>
        assert.match(panes, new RegExp('id="' + id + '"'), id));
    assert.match(thread, /id="m-assist-prompts-empty"/);
    ["queued-edit", "queued-cancel", "queued-save", "save-skill"].forEach((action) => assert.match(thread, new RegExp('data-assist-action="' + action + '"'), action));
    ["memory-add", "memory-edit", "memory-save", "memory-forget", "lesson-delete", "skill-share", "skill-retire", "skill-save", "skill-back"].forEach((action) =>
        assert.match(panes, new RegExp('data-assist-action="' + action + '"'), action));
    ["data-assist-response-action", "data-assist-file", "data-assist-prompt"].forEach((attr) => assert.match(thread, new RegExp(attr), attr));
    assert.match(composer, /data-assist-attachment/);
    // m-rich-text: the dropdown and the proposal with its three buttons, and the template compiles
    const rich = qvt.components["m-rich-text"];
    ["data-assist-text-actions", "data-assist-text-action", "data-assist-text-proposal", 'data-assist-text-apply="replace"', 'data-assist-text-apply="insert"',
        'data-assist-text-apply="discard"'].forEach((hook) => assert.ok(rich.template.indexOf(hook) >= 0, hook));
    const errors = [];
    compiler.compile(rich.template, { mode: "function", onError: (err) => errors.push(err.message) });
    assert.deepEqual(errors, []);
    // the toolbar's list: none when Assist is off or the field is a shared document
    const textActions = rich.computed.textActions;
    s.available = true;
    s.bootstrap = { features: { textActions: true } };
    s.off = {};
    try {
        assert.equal(textActions.call({ collab: null }).length, 4);
        assert.equal(textActions.call({ collab: { docKey: "WikiPage:1" } }).length, 0);
        s.bootstrap = { features: {} };
        assert.equal(textActions.call({ collab: null }).length, 0);
    } finally { Object.assign(s, before); }
});

test("a fact the agent kept is a Remembered note with its memory id, once; a proposed lesson a note of its own", () => {
    const state = assist.emptyState();
    const ctx = { clientId: "tab-a", followOn: true };
    assist.snapshot(state, { conversation: { conversationId: "C1" }, runs: [{ runId: "R1", state: "TASK_STATE_WORKING", lastEventSeq: 0 }] }, ctx);
    assist.apply(state, "R1", ev(1, "memory.saved", { memoryId: "M9", text: "Ships from Denver", temporary: false }), ctx);
    assist.apply(state, "R1", ev(1, "memory.saved", { memoryId: "M9", text: "Ships from Denver" }), ctx);
    assist.apply(state, "R1", ev(2, "lesson.proposed", { lessonId: "L1", text: "Lock the board first", anchor: "skill widget-board" }), ctx);
    const notes = assist.threadRows(state).filter((row) => row.kind === "note");
    assert.deepEqual(notes.map((row) => [row.memoryId || null, row.remembered || row.lesson]), [["M9", "Ships from Denver"], [null, "Lock the board first"]]);
    assert.equal(notes[0].forgotten, false);
    assert.equal(notes[1].anchor, "skill widget-board");
});

test("a conversation the user asked to summarize says so until its next run takes the request", () => {
    const state = assist.emptyState();
    assert.equal(state.summarizeNext, false);
    assist.snapshot(state, { conversation: { conversationId: "C9", summarizeNext: true }, items: [] }, ctx);
    assert.equal(state.summarizeNext, true);
    // the snapshot after the run took it
    assist.snapshot(state, { conversation: { conversationId: "C9", summarizeNext: false }, items: [] }, ctx);
    assert.equal(state.summarizeNext, false);
    // a snapshot that does not say leaves it as it is
    state.summarizeNext = true;
    assist.snapshot(state, { conversation: { conversationId: "C9" }, items: [] }, ctx);
    assert.equal(state.summarizeNext, true);
    assert.ok(assist.labels.summarizeEarlier && assist.labels.summarizeNext && assist.labels.undo);
});

test("Assist settings: a list filtered by every word, counted, and its rows turned on or off at once and put back", () => {
    const permissions = [
        { id: "AgentUse", description: "Use agents", groups: [{ userGroupId: "AST", description: "Assist users" }], on: true, locked: true, why: "Assist needs it" },
        { id: "ORDER_VIEW", description: "View orders", groups: [{ userGroupId: "SALES", description: "Sales team" }], on: true },
        { id: "ORDER_EDIT", description: "Edit orders", groups: [{ userGroupId: "SALES", description: "Sales team" }], on: false }
    ];
    assert.deepEqual(assist.settingsFilter("permissions", permissions, "").map((row) => row.id), ["AgentUse", "ORDER_VIEW", "ORDER_EDIT"]);
    assert.deepEqual(assist.settingsFilter("permissions", permissions, "sales edit").map((row) => row.id), ["ORDER_EDIT"]);
    assert.deepEqual(assist.settingsFilter("permissions", permissions, "ORDER").map((row) => row.id), ["ORDER_VIEW", "ORDER_EDIT"]);
    assert.deepEqual(assist.settingsCounts(permissions), { on: 2, off: 1 });
    // a locked row and a deny are never changed, in bulk either
    assert.equal(assist.settingsEditable(permissions[0]), false);
    assert.equal(assist.settingsEditable({ artifactGroupId: "G", deny: true, on: true }), false);
    assert.deepEqual(assist.settingsBulkIds("permissions", permissions, false), ["ORDER_VIEW"]);
    assert.deepEqual(assist.settingsBulkIds("permissions", permissions, true), ["ORDER_EDIT"]);
    assert.deepEqual(assist.settingsParams("permissions", ["ORDER_VIEW"], false, "assist"), { kind: "permission", on: "false", id: "ORDER_VIEW", agentId: "assist" });
    assert.deepEqual(assist.settingsParams("authorizations", ["G1", "G2"], true, null), { kind: "authz", on: "true", ids: ["G1", "G2"] });
    assert.equal(assist.settingsParams("tools", [], true), null);
    assert.equal(assist.settingsId("tools", { name: "screen" }), "screen");
    // the optimistic change, and putting it back
    const data = { permissions };
    const before = assist.settingsMark(data, "permissions", ["ORDER_VIEW", "ORDER_EDIT"], false);
    assert.deepEqual(before, { ORDER_VIEW: true, ORDER_EDIT: false });
    assert.deepEqual(permissions.map((row) => row.on), [true, false, false]);
    assist.settingsRestore(data, "permissions", before);
    assert.deepEqual(permissions.map((row) => row.on), [true, true, false]);
    assert.ok(assist.labels.settings && assist.labels.settingsNote.indexOf("MCP, A2A and chat agents keep your full access") > 0);
    // more ids than one call takes go in calls of at most that many
    const many = Array.from({ length: 1201 }, (_, at) => "T" + at);
    assert.deepEqual(assist.settingsChunks(many, assist.SETTINGS_MAX_IDS).map((chunk) => chunk.length), [500, 500, 201]);
});

test("the labels in the user's language: each English label through the catalog once, the English kept, a missing one left", () => {
    const saved = Object.assign({}, assist.labels);
    const savedEn = assist.labelsEn;
    try {
        assist.labelsEn = null;
        const catalog = { "New conversation": "Nueva conversación", "At most {n} files": "Como máximo {n} archivos" };
        assist.localizeLabels((text) => catalog[text] || text);
        assert.equal(assist.labels.newConversation, "Nueva conversación");
        assert.equal(assist.labels.attachTooMany.replace("{n}", 3), "Como máximo 3 archivos", "a placeholder survives");
        assert.equal(assist.labels.history, "History", "a label the catalog lacks stays English");
        assert.equal(assist.labelsEn.newConversation, "New conversation");
        // again, from the English: a second catalog replaces the first rather than translating a translation
        assist.localizeLabels((text) => (text === "New conversation" ? "新建对话" : ""));
        assert.equal(assist.labels.newConversation, "新建对话");
        assert.equal(assist.labels.attachTooMany, "At most {n} files", "an empty answer keeps the English");
    } finally {
        Object.assign(assist.labels, saved);
        assist.labelsEn = savedEn;
    }
});

test("Translate's languages come from bootstrap, the user's first; a row without a code is dropped", () => {
    const saved = assist.state.bootstrap;
    try {
        assist.state.bootstrap = { features: { languages: [{ code: "es", name: "Spanish" }, { name: "no code" }, null, { code: "de", name: "German" }] } };
        assert.deepEqual(assist.textLanguages().map((one) => one.code), ["es", "de"]);
        assist.state.bootstrap = { features: {} };
        assert.deepEqual(assist.textLanguages(), [], "an older server: no select");
    } finally {
        assist.state.bootstrap = saved;
    }
});

test("the history's params: search, a filter, the page's record for This record, and none without one", () => {
    const history = { search: "price", filter: "all" };
    assert.deepEqual(assist.historyParams(history, null, 0), { search: "price", pageSize: 50, pageIndex: 0 });
    assert.deepEqual(assist.historyParams({ filter: "waiting" }, null, 2), { search: null, pageSize: 50, pageIndex: 2, filter: "waiting" });
    const record = { entity: "mantle.order.OrderHeader", id: 100, title: "Order 100" };
    assert.deepEqual(assist.historyParams({ filter: "record" }, record, 0),
        { search: null, pageSize: 50, pageIndex: 0, filter: "record", recordEntityName: "mantle.order.OrderHeader", recordId: "100" });
    assert.equal(assist.historyParams({ filter: "record" }, null, 0), null, "This record with no record on the page asks nothing");
    assert.equal(assist.historyParams({ filter: "record" }, { entity: "x" }, 0), null);
});

test("the phone's View page pill: a navigation or a hand-off folds the open drawer below 600 px, never a float or a wide screen", () => {
    const phone = { phone: true, open: true, floated: false };
    assert.equal(assist.shouldFold("ui.navigate", phone), true);
    assert.equal(assist.shouldFold("handoff.started", phone), true);
    assert.equal(assist.shouldFold("ui.fill", phone), false, "a fill on the page shown keeps the drawer");
    assert.equal(assist.shouldFold("ui.navigate", { phone: false, open: true }), false);
    assert.equal(assist.shouldFold("ui.navigate", { phone: true, open: false }), false, "nothing to fold");
    assert.equal(assist.shouldFold("handoff.started", { phone: true, open: true, floated: true }), false);
});

test("the canvas's modes: Wide lets the drawer reach 45% of the window, the Canvas tab and Open in page put the drawer aside", () => {
    assert.deepEqual(assist.widthLimits(1280, false), { min: 320, max: 720 });
    assert.deepEqual(assist.widthLimits(1280, true), { min: 320, max: 720 }, "45% of 1280 is less than 720");
    assert.deepEqual(assist.widthLimits(2560, true), { min: 320, max: 1152 });
    const s = assist.state;
    const saved = { open: s.open, folded: s.folded, canvasPage: s.canvasPage };
    try {
        s.open = true;
        assist.canvasTab();
        assert.deepEqual([s.open, s.folded], [false, "canvas"], "the phone's Canvas tab folds the drawer to the tabs");
        s.open = true; s.folded = false;
        assist.canvasPageMode();
        assert.deepEqual([s.open, s.canvasPage], [false, true], "Open in page");
    } finally {
        Object.assign(s, saved);
    }
});

test("linked documents stay separate from uploaded files, including retries, and only receipts link", () => {
    const source = { kind: "drive", driveId: "personal", path: "prices.xlsx" };
    const state = assist.emptyState();
    assist.addOutgoing(state, "m-doc", "compare", [{ fileName: "invoice.pdf", attachmentId: "1" }, { fileName: "prices.xlsx", document: source }]);
    const item = state.items[0];
    assert.deepEqual(item.attachmentIds, ["1"]);
    assert.deepEqual(item.documents, [source]);
    const turn = assist.turnParams({ text: "compare", attachments: item.attachmentIds, documents: item.documents });
    assert.equal(assist.callParams(turn).documents, JSON.stringify([source]));
    const row = { kind: "step", toolCallId: "c", name: "document_read", arguments: '{"ref":"D2"}', result: JSON.stringify({ callId: "c", documentRef: "D2",
        citations: [{ cite: "D2.a.0.0", at: { cells: "B2:B3" } }, { cite: "javascript:unsafe", at: {} }] }) };
    assert.deepEqual(assist.documentCitations(row).map((c) => c.label), ["D2 · cells B2:B3"]);
    assert.deepEqual(assist.documentCitations(Object.assign({}, row, { kind: "text" })), []);
    assert.deepEqual(assist.documentCitations(Object.assign({}, row, { toolCallId: "other" })), []);
    assert.deepEqual(assist.documentCitations({ ...row, name: "data" }), []);
    assert.deepEqual(assist.documentCitations({ ...row, arguments: '{"ref":"D3"}' }), []);
    const lazy = { ...row, name: "run_tool", arguments: { name: "document_search", parameters: { ref: "D2" } } };
    assert.equal(assist.documentCitations(lazy).length, 1);
    assert.equal(assist.documentCitations({ ...lazy, arguments: { name: " document_read ", parameters: '{"ref":"D2"}' } }).length, 1);
    assert.deepEqual(assist.documentCitations({ ...lazy, arguments: { name: "other", parameters: { ref: "D2" } } }), []);
    assert.equal(assist.documentUrl({ kind: "unknown", url: "https://example.org" }), null);
});

test("a screen opt-out covers document selection even when a menu has focus outside the screen", () => {
    const before = assist.state;
    const screen = document.createElement("div");
    screen.setAttribute("data-ai-opt-out", "screen");
    document.body.appendChild(screen);
    try {
        assist.state = { available: true, bootstrap: { features: { documents: true } }, off: {}, attachments: [] };
        assert.equal(assist.featureOn("documents"), false);
        assert.equal(assist.addDocument({ kind: "drive", driveId: "private", path: "file" }), false);
        assert.equal(assist.state.attachments.length, 0);
        screen.remove();
        assert.equal(assist.featureOn("documents"), true);
    } finally {
        screen.remove();
        assist.state = before;
    }
});
