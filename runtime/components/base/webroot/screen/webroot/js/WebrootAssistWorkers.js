/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

/*
 * The worker agents of a conversation in the drawer (moqui.assist.workers; docs/ai/Assist.md "Workers" is the contract):
 *   - one card in the thread for the tasks of a run (m-assist-workers): a worker at work with its state in plain words, its
 *     last tool line, its time, tokens and cost and the model that answers, with Open and Stop; a finished one is one line;
 *   - a worker's approval or question under its title, with the card it has anywhere (m-assist-card);
 *   - the answer of a worker that keeps to local models, which waits for the user (m-assist-worker-answer): whole, as plain
 *     text, with where it would go, and Send it, Edit and send, or Say only that it is done (POST taskAnswer);
 *   - a worker's thread, read in the place of the conversation with a way back (m-assist-worker-bar), and the link that opens a
 *     conversation at the card of one task (?assist=<conversationId>&assistTask=<taskId>).
 *
 * Loaded after WebrootAssist.js and before WebrootVue.qvt.js (qapps.xml). The store's part is pure and tested without a page.
 */
(function (root) {
    "use strict";

    const moqui = root.moqui;
    const assist = moqui && moqui.assist;
    if (!assist) return;
    const S = () => assist.state;

    // localized with the drawer's own when Assist starts (assist.localizeLabels)
    Object.assign(assist.labels, {
        workers: "Workers", workerAsks: "A worker waits for you", workerOpen: "Open", workerOpenNote: "Open the thread of this worker",
        workerWorking: "Working", workerWaits: "Waits for you", workerDecide: "Waits for your decision", workerDone: "Done", workerFailed: "Failed",
        workerStoppedYou: "You stopped it", workerStopped: "Stopped by {name}", workerStoppedWith: "Stopped with {name}",
        workerFallback: "fallback", workerAt: "at {at}", workerMinutes: "min", workerHours: "h",
        workerSent: "You sent its answer", workerSentEdit: "You sent your own text of its answer", workerSentDone: "You said only that it is done",
        workerTimedOut: "The time to decide ran out, so {name} was told only that it is done", workerKept: "Its answer was not sent on",
        workerAnswer: "Its answer", workerHidden: "{count} hidden characters were taken out of it.", workerHiddenOne: "1 hidden character was taken out of it.", workerAgain: "You sent it, and {name} runs on another model now, so nothing was sent. Decide again.",
        workerKeeps: "What you send stays in this conversation, which from then on keeps to that provider and to models on this site.", workerShowAll: "Show all of it", workerShowLess: "Show less", workerNoText: "It left no text.", workerRunsOn: "{name} runs on {model}. This answer has not been sent there.",
        workerRunsLocal: "{name} runs on {model}, which is on this site now. This answer has not been sent there.",
        workerRunsUnknown: "Where it would go could not be read now.",
        workerFiles: "Pictures it names", workerFilesGo: "They go with the answer if you send it as it is, and not with your own text.",
        workerUntil: "If you do not decide by {date}, {name} is told only that it is done.",
        workerSend: "Send it", workerEdit: "Edit and send", workerSayDone: "Say only that it is done", workerEditLabel: "What {name} gets in its place", workerSendEdit: "Send this text",
        workerReading: "You read the thread of a worker: {title}", workerBack: "Back to {title}", workerBackTo: "Back to the conversation"
    });

    const fill = (text, values) => Object.keys(values).reduce((out, key) => out.split("{" + key + "}").join(String(values[key])), String(text || ""));

    const workers = {
        // ---- the store ----

        snapshot(state, data) {
            const at = Date.now();
            const before = {};
            (state.tasks || []).forEach((task) => { before[task.taskId] = task; });
            state.tasks = (Array.isArray(data.tasks) ? data.tasks : []).map((task) => Object.assign({}, task, { at }));
            // what the last call was, heard live a moment ago, is newer than none
            state.tasks.forEach((task) => { const was = before[task.taskId]; if (was && task.state === "working" && !task.lastLine && was.turn === task.turn) task.lastLine = was.lastLine; });
            state.openedFrom = (data.conversation && data.conversation.openedFrom) || null;
            return state;
        },
        // what a worker does now (the live event worker.step)
        stepped(state, payload) {
            const task = (state.tasks || []).find((one) => one.runId === payload.workerRunId && one.state === "working");
            if (task) task.lastLine = String(payload.line || "");
        },
        // the call that gave a task, which its card says in its place
        isGiven(state, row) { return row.kind === "step" && (state.tasks || []).some((task) => task.toolCallId && task.toolCallId === row.toolCallId); },
        isOpen(task) { return task.state === "working" || !!task.answer; },
        // the cards that wait for the user with a worker's run: its approvals, questions and hand-offs
        waitingOf(state, task) {
            const of = (cards, kind, id, waits) => Object.keys(cards || {}).map((key) => cards[key]).filter((card) => card.runId === task.runId && waits(card))
                .map((card) => ({ kind, key: kind + card[id], card }));
            return of(state.approvals, "approval", "approvalId", (card) => card.status === "pending")
                .concat(of(state.questions, "question", "questionId", (card) => card.status === "open"), of(state.handoffs, "handoff", "handoffId", (card) => card.status === "watching" || card.status === "failed"));
        },
        // whether a card is a worker's, which shows under its title and nowhere else
        isWorkers(state, card) { return !!card && (state.tasks || []).some((task) => task.runId === card.runId); },
        asksUser(state) { return (state.tasks || []).some((task) => task.answer || workers.waitingOf(state, task).length); },
        // a task's state in plain words, and the icon beside them
        stateOf(state, task, labels) {
            const asks = task.answer || task.waitsFor || workers.waitingOf(state, task).length;
            if (task.answer) return { text: labels.workerDecide, icon: "sym_o_pending_actions", color: "warning", asks: true };
            if (task.state === "working") return asks ? { text: labels.workerWaits, icon: "sym_o_pending_actions", color: "warning", asks: true } : { text: labels.workerWorking, icon: "", asks: false };
            if (task.state === "completed") return { text: labels.workerDone, icon: "sym_o_check_circle", color: "positive", asks: false };
            if (task.state === "failed") return { text: labels.workerFailed, icon: "sym_o_error", color: "negative", asks: false };
            const why = task.cause === "stopped" ? labels.workerStoppedYou : task.cause === "manager-ended" ? labels.workerStoppedWith : labels.workerStopped;
            return { text: why, icon: "sym_o_block", color: "", asks: false };
        },
        // what became of an answer that was the user's to send; "" for one that was not
        sentOf(task, labels) {
            if (task.timedOut) return labels.workerTimedOut;
            if (task.sentAs) return { send: labels.workerSent, edit: labels.workerSentEdit, done: labels.workerSentDone }[task.sentAs] || "";
            // the agent that asked for it ended before it had it
            const unread = task.delivery === "disposed" && task.state !== "canceled";
            return unread || task.delivery === "withheld" ? labels.workerKept : "";
        },
        // the seconds since a worker began, those of one at work with the time since they were read
        secondsOf(task, now) { return (Number(task.seconds) || 0) + (task.state === "working" ? Math.max(0, Math.floor((now - (task.at || now)) / 1000)) : 0); },
        timeText(seconds, labels) {
            if (seconds < 60) return seconds + " " + labels.seconds;
            if (seconds < 3600) return Math.floor(seconds / 60) + " " + labels.workerMinutes;
            return Math.floor(seconds / 3600) + " " + labels.workerHours + " " + Math.floor((seconds % 3600) / 60) + " " + labels.workerMinutes;
        },
        // "Explore · 2 min · 1,240 tokens · 0.02 · Qwen4 (fallback)"
        metaOf(task, labels, now) {
            const spend = task.spend || [];
            const tokens = spend.reduce((sum, one) => sum + (Number(one.inputTokens) || 0) + (Number(one.outputTokens) || 0), 0);
            const cost = spend.reduce((sum, one) => sum + (Number(one.cost) || 0), 0);
            const parts = [task.agentName || task.agentId, workers.secondsOf(task, now) ? workers.timeText(workers.secondsOf(task, now), labels) : ""];
            if (tokens) parts.push(tokens.toLocaleString() + " " + labels.tokens);
            if (cost) parts.push(Number(cost.toFixed(4)) + " " + labels.cost);
            if (task.model) parts.push(task.model.name + (task.fellBackFrom ? " (" + labels.workerFallback + ")" : ""));
            return parts.filter((part) => part).join(" · ");
        },
        // where the answer would go, from the server's word on the endpoint itself
        goesTo(answer, labels) {
            const to = answer && answer.to;
            if (!to || !to.name) return labels.workerRunsUnknown;
            const model = to.name + (to.at ? ", " + fill(labels.workerAt, { at: to.at }) : "");
            return fill(to.local ? labels.workerRunsLocal : labels.workerRunsOn, { model });
        },
        // The rows of the thread with a card for the tasks of each run after what the run said; of one whose messages are not
        // loaded only what is open, at the end.
        rowsWith(state, rows) {
            const tasks = state.tasks || [];
            if (!tasks.length) return rows;
            const byRun = {};
            tasks.forEach((task) => { (byRun[task.managerRunId] = byRun[task.managerRunId] || []).push(task); });
            const last = {};
            rows.forEach((row, index) => { if (row.runId && byRun[row.runId]) last[row.runId] = index; });
            const out = [];
            const card = (runId, list) => ({ key: "workers:" + runId, kind: "workers", runId, tasks: list });
            rows.forEach((row, index) => {
                // before the line that the run is done
                const ends = row.runId && last[row.runId] === index;
                if (ends && row.kind === "done") out.push(card(row.runId, byRun[row.runId]));
                if (!workers.isGiven(state, row)) out.push(row);
                if (ends && row.kind !== "done") out.push(card(row.runId, byRun[row.runId]));
            });
            Object.keys(byRun).filter((runId) => last[runId] === undefined).forEach((runId) => {
                const open = runId === state.activeRunId ? byRun[runId] : byRun[runId].filter(workers.isOpen);
                if (open.length) out.push(card(runId, open));
            });
            return out;
        },

        // ---- the acts ----

        stop(task) {
            return assist.busy("worker:" + task.taskId, assist.call("cancel", { runId: task.runId }, "POST").then(() => assist.refresh(), (err) => { S().error = err.errors; assist.refresh(); }));
        },
        // the user's decision on an answer: send, edit (with the text in its place) or done
        answer(task, as, text) {
            const params = { taskId: task.taskId, as, shown: task.answer.shown };
            if (as === "edit") params.text = text;
            return assist.busy("worker:" + task.taskId, assist.call("taskAnswer", params, "POST").then((json) => {
                // as the conversation will say it, so nothing is decided twice meanwhile
                delete S().workerDrafts[task.taskId];
                Object.assign(task, { answer: null, sentAs: json.sentAs || as, delivery: "pending" });
                assist.resume();
                assist.refresh();
                assist.refreshTasks();
                return json;
            }, (err) => {
                S().error = err.errors;
                assist.refresh();
                throw err;
            }));
        },
        // a worker's thread in the place of the conversation
        open(task) {
            return assist.load(task.conversationId, { pane: "chat" }).then(() => setTimeout(() => {
                const back = root.document && root.document.querySelector('[data-assist-action="worker-back"]');
                if (back) back.focus();
            }, 80)).catch((err) => { S().error = err.errors; });
        },
        // a conversation at the card of one of its tasks (a link's, a room card's): another user's says what a missing one does
        openAt(conversationId, taskId) {
            assist.openDrawer();
            S().pane = "chat";
            return assist.load(conversationId, { pane: "chat" }).then(() => {
                if (taskId) setTimeout(() => { if (assist.threadVm) assist.threadVm.showTask(taskId); }, 80);
            }, (err) => { S().error = err.errors; });
        },
        back() {
            const from = S().convo.openedFrom;
            return from ? workers.openAt(from.conversationId, from.taskId) : Promise.resolve();
        },
        // {conversationId, taskId} of a link to Assist (?assist=, with &assistTask= for one card); null for another
        linkOf(url) {
            const query = String(url || "").split("#")[0].split("?")[1] || "";
            const of = (name) => {
                const given = query.split("&").map((one) => one.split("=")).find((one) => one[0] === name);
                try { return given && given[1] ? decodeURIComponent(given[1]) : null; } catch (err) { return null; }
            };
            const conversationId = of("assist");
            return conversationId ? { conversationId, taskId: of("assistTask") } : null;
        }
    };
    assist.workers = workers;

    const components = {};
    const st = () => S();
    const labelsOf = () => assist.namedLabels();

    // The answer that waits: the whole of it, where it would go, until when, and the three choices.
    components["m-assist-worker-answer"] = {
        name: "mAssistWorkerAnswer",
        props: { task: { type: Object, required: true } },
        // a text being written outlives the card: another pane, another conversation
        data() { const draft = S().workerDrafts[this.task.taskId]; return { editing: draft !== undefined, text: draft || "", all: false }; },
        computed: {
            labels() { return labelsOf(); },
            answer() { return this.task.answer || {}; },
            known() { return !!(this.answer.to && this.answer.to.name); },
            // a text that is the answer itself is sent by Send it, which the user chose to do
            changed() { return !!this.text.trim() && this.text.trim() !== String(this.answer.text || "").trim(); },
            hidden() { const count = this.answer.hidden; return !count ? "" : count === 1 ? this.labels.workerHiddenOne : fill(this.labels.workerHidden, { count }); },
            goesTo() { return workers.goesTo(this.answer, this.labels); },
            until() { return this.answer.until ? fill(this.labels.workerUntil, { date: new Date(this.answer.until).toLocaleString([], { dateStyle: "medium", timeStyle: "short" }) }) : ""; },
            images() { return this.answer.images || []; },
            // it scrolls in its box; a shorter one is there whole
            long() { const text = this.answer.text || ""; return text.length > 900 || text.split("\n").length > 14; },
            busy() { return !!st().busy["worker:" + this.task.taskId]; }
        },
        watch: {
            text(text) { if (this.editing) st().workerDrafts[this.task.taskId] = text; }
        },
        methods: {
            edit() { this.text = this.answer.yours || this.answer.text || ""; this.editing = true; },
            // back on the button that began it
            stopEditing() { this.editing = false; delete st().workerDrafts[this.task.taskId]; this.$nextTick(() => { const el = this.$el.querySelector('[data-assist-action="worker-edit"]'); if (el) el.focus(); }); },
            decide(as) { workers.answer(this.task, as, this.text).catch(() => {}); }
        },
        template:
            '<div class="m-assist-worker-answer q-mt-xs" data-assist-worker-answer>' +
                '<div class="text-caption text-weight-medium">{{labels.workerAnswer}}</div>' +
                '<div v-if="!editing" class="m-assist-pre m-assist-worker-text" :class="{\'m-assist-worker-text--all\': all || !long}" tabindex="0" role="region" :aria-label="labels.workerAnswer + \': \' + task.title">{{answer.text || labels.workerNoText}}</div>' +
                '<q-btn v-if="!editing && long" flat dense no-caps size="sm" :icon="all ? \'sym_o_unfold_less\' : \'sym_o_unfold_more\'" :label="all ? labels.workerShowLess : labels.workerShowAll" data-assist-action="worker-all" @click="all = !all"></q-btn>' +
                '<q-input v-if="editing" v-model="text" type="textarea" autogrow dense outlined autofocus class="m-assist-worker-text" :label="labels.workerEditLabel" data-assist-worker-text @keydown.esc.prevent.stop="stopEditing"></q-input>' +
                '<div v-if="hidden" class="text-caption text-warning" data-assist-worker-hidden>{{hidden}}</div>' +
                '<div v-if="images.length" class="text-caption q-mt-xs" data-assist-worker-files><m-assist-images :images="images"></m-assist-images>{{labels.workerFiles}}: {{images.map((image) => image.name).join(", ")}}. {{labels.workerFilesGo}}</div>' +
                '<div v-if="answer.again" class="text-caption text-warning q-mt-xs" data-assist-worker-again>{{labels.workerAgain}}</div>' +
                '<div class="text-caption q-mt-xs" data-assist-worker-to>{{goesTo}}</div>' +
                '<div v-if="known && !answer.to.local" class="text-caption m-muted" data-assist-worker-keeps>{{labels.workerKeeps}}</div>' +
                '<div v-if="until" class="text-caption m-muted" data-assist-worker-until>{{until}}</div>' +
                // the three look alike and none has the focus by itself; under Edit and send comes Cancel, so a second click sends nothing
                '<div class="row q-gutter-xs q-mt-xs m-assist-worker-choices">' +
                    '<template v-if="!editing">' +
                        '<q-btn unelevated no-caps dense class="m-btn-tonal" :label="labels.workerSend" :loading="busy" :disable="!known" data-assist-action="worker-send" @click="decide(\'send\')"></q-btn>' +
                        '<q-btn unelevated no-caps dense class="m-btn-tonal" :label="labels.workerEdit" :disable="busy || !known" data-assist-action="worker-edit" @click="edit"></q-btn>' +
                        '<q-btn unelevated no-caps dense class="m-btn-tonal" :label="labels.workerSayDone" :disable="busy" data-assist-action="worker-done" @click="decide(\'done\')"></q-btn></template>' +
                    '<template v-else><q-btn unelevated no-caps dense class="m-btn-tonal invisible" :label="labels.workerSend" tabindex="-1" aria-hidden="true"></q-btn>' +
                        '<q-btn unelevated no-caps dense class="m-btn-tonal" :label="labels.cancel" :disable="busy" data-assist-action="worker-edit-cancel" @click="stopEditing"></q-btn><q-space></q-space>' +
                        '<q-btn unelevated no-caps dense class="m-btn-tonal" :label="labels.workerSendEdit" :loading="busy" :disable="!known || !changed" data-assist-action="worker-send-edit" @click="decide(\'edit\')"></q-btn></template>' +
                '</div>' +
            '</div>'
    };

    // The tasks of one run.
    components["m-assist-workers"] = {
        name: "mAssistWorkers",
        props: { tasks: { type: Array, required: true } },
        data() { return { now: Date.now() }; },
        computed: {
            labels() { return labelsOf(); },
            rows() {
                const convo = st().convo, labels = this.labels;
                return this.tasks.map((task) => ({ task, open: workers.isOpen(task), state: workers.stateOf(convo, task, labels), sent: workers.sentOf(task, labels),
                    meta: workers.metaOf(task, labels, this.now), waiting: workers.waitingOf(convo, task) }));
            }
        },
        mounted() { this.timer = setInterval(() => { if (this.tasks.some((task) => task.state === "working")) this.now = Date.now(); }, 5000); },
        beforeUnmount() { clearInterval(this.timer); },
        methods: {
            busy(task) { return !!st().busy["worker:" + task.taskId]; },
            openOne(task) { workers.open(task); },
            stop(task) { workers.stop(task); }
        },
        template:
            '<q-card flat bordered class="m-assist-card m-assist-workers q-mb-sm" data-assist-card="workers" role="group" :aria-label="labels.workers">' +
                '<div v-for="row in rows" :key="row.task.taskId" class="m-assist-worker q-px-sm q-py-xs" :data-assist-worker="row.task.taskId" :data-state="row.task.state" :data-asks="row.state.asks ? \'true\' : undefined" tabindex="-1">' +
                    '<div class="row items-center no-wrap">' +
                        '<q-spinner v-if="!row.state.icon" size="14px" class="q-mr-xs m-assist-worker-icon" aria-hidden="true"></q-spinner><q-icon v-else :name="row.state.icon" :color="row.state.color || undefined" size="xs" class="q-mr-xs m-assist-worker-icon" aria-hidden="true"></q-icon>' +
                        '<span class="m-assist-worker-title" :class="{\'text-weight-medium m-assist-worker-title--open\': row.open}" :title="row.task.title">{{row.task.title}}</span>' +
                        '<span class="m-assist-worker-state text-caption q-pl-sm" data-assist-worker-state>{{row.state.text}}</span>' +
                        '<span v-if="!row.open" class="m-assist-worker-meta ellipsis text-caption m-muted q-pl-sm" :title="row.meta">{{row.meta}}</span><q-space></q-space>' +
                        '<q-btn flat dense no-caps size="sm" :label="labels.workerOpen" :aria-label="labels.workerOpenNote + \': \' + row.task.title" data-assist-action="worker-open" @click="openOne(row.task)"></q-btn>' +
                        '<q-btn v-if="row.task.state === \'working\'" flat dense no-caps size="sm" color="negative" :label="labels.stop" :aria-label="labels.stop + \': \' + row.task.title" :loading="busy(row.task)" data-assist-action="worker-stop" @click="stop(row.task)"></q-btn>' +
                    '</div>' +
                    '<div v-if="row.open" class="text-caption m-muted" data-assist-worker-meta>{{row.meta}}</div>' +
                    '<div v-if="row.task.state === \'working\' && row.task.lastLine && !row.waiting.length" class="text-caption ellipsis m-muted" data-assist-worker-line :title="row.task.lastLine">{{row.task.lastLine}}</div>' +
                    '<div v-if="row.sent" class="text-caption m-muted" data-assist-worker-sent>{{row.sent}}</div>' +
                    '<m-assist-card v-for="one in row.waiting" :key="one.key" :kind="one.kind" :card="one.card" class="q-mt-xs"></m-assist-card>' +
                    '<m-assist-worker-answer v-if="row.task.answer" :key="row.task.answer.shown" :task="row.task"></m-assist-worker-answer>' +
                '</div>' +
            '</q-card>'
    };

    // In the composer's place while a worker's thread is read: whose it is, and back to the card it was opened from.
    components["m-assist-worker-bar"] = {
        name: "mAssistWorkerBar",
        props: { from: { type: Object, required: true } },
        computed: {
            labels() { return labelsOf(); },
            reading() { return fill(this.labels.workerReading, { title: this.from.taskTitle || "" }); },
            backLabel() { return this.from.title ? fill(this.labels.workerBack, { title: this.from.title }) : this.labels.workerBackTo; }
        },
        methods: { back() { workers.back(); } },
        template:
            '<div class="m-assist-worker-bar q-pa-sm" id="m-assist-worker-bar"><div class="text-caption m-muted">{{reading}}</div>' +
                '<q-btn unelevated no-caps dense class="m-btn-tonal m-assist-worker-back" icon="sym_o_arrow_back" :label="backLabel" data-assist-action="worker-back" @click="back"></q-btn></div>'
    };

    // Before WebrootVue.qvt.js its registry takes them; after it they are registered late on the running application.
    const qvt = moqui.qvt;
    const registry = moqui.qvtComponents = moqui.qvtComponents || {};
    Object.keys(components).forEach((name) => { if (qvt && qvt.registerLate) qvt.registerLate(name, components[name]); else registry[name] = components[name]; });
    Object.assign(assist.components, components);
})(globalThis);
