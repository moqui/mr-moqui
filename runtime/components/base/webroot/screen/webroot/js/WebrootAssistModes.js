/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

/*
 * The modes of Assist and its plans in the drawer (moqui.assist.modes; docs/ai/Assist.md "Modes" is the contract):
 *   - the mode of the conversation: Manual (each change asks), Plan (nothing changes until the user approves a plan) or
 *     Auto-approve where the server lists it. The chip under the composer (m-assist-mode) shows it, and a click, its menu,
 *     Shift+Tab in the composer, /plan and /mode change it;
 *   - the plan's card (m-assist-plan, an approval of the kind "plan"): the plan, its decisions, and its steps as they are done;
 *   - what the mode says of a step (m-assist-step-mode): a write Plan refused, a plan file it wrote, which opens in Dev AIDE,
 *     and what Auto-approve did with it (js/WebrootAssistAuto.js).
 *
 * Loaded after WebrootAssist.js and before WebrootVue.qvt.js (qapps.xml), whose registry takes its components. The drawer
 * works without it: an agent then has no modes to choose. The store's part is pure and tested without a page.
 */
// hemp: webroot:outline/AssistDrawer
(function (root) {
    "use strict";

    const moqui = root.moqui;
    const assist = moqui && moqui.assist;
    if (!assist) return;
    const S = () => assist.state;

    // localized with the drawer's own when Assist starts (assist.localizeLabels)
    Object.assign(assist.labels, {
        mode: "Mode", modeChoose: "Choose the mode", modeManual: "Manual", modePlan: "Plan", modePlanFirst: "Plan first", modeAutoApprove: "Auto-approve",
        modeManualNote: "Looks on its own; asks before each change", modePlanNote: "Looks and plans; changes nothing until you approve",
        modeAutoNote: "Safe changes are approved for you; the others ask",
        modeKeys: "Shift+Tab in the message changes it", modeNextStep: "from the next step", modeNone: "this agent has no modes to choose",
        modeHelp: "/plan [text] plans first, /mode {modes} picks the mode.", modeRefused: "Not done: Plan is on, so nothing was changed",
        planApproveManual: "Approve, ask for each change", planApproveManualAssist: "Approve, show me each step", planApproveAuto: "Approve, auto-approve",
        planKeep: "Keep planning", planFeedback: "What should change in the plan?", planEdit: "Edit the plan", planDiscardEdits: "Discard my edits",
        planText: "The plan, in Markdown", planSteps: "Its steps, one a line", planShow: "Show the plan", planHide: "Hide the plan", planShowAll: "Show all of it", planShowLess: "Show less",
        planStepDone: "done", planStepOpen: "not done yet", planProgress: "{done} of {count} steps done",
        planTried: "Tried first, with nothing kept", planNotTried: "Nothing was tried first", planOpenFile: "Open in Dev AIDE",
        planSentBack: "Changes asked", planSuperseded: "Replaced by a newer plan", planCompleted: "Completed", planGoOn: "Go on with the plan",
        planExpiredNote: "Its time ran out and nothing was changed. The plan is kept."
    });

    const ICONS = { manual: "sym_o_back_hand", plan: "sym_o_map", auto: "sym_o_fast_forward" };
    const DEV_PATH = "/apps/dev";
    // tools that show what a step would do with nothing kept
    const TRIES = ["try_service", "run_specs"];

    const plain = (text) => String(text || "").replace(/`([^`]+)`/g, "$1");
    const parsed = (text) => { try { return text && typeof text === "object" ? text : JSON.parse(text || "{}") || {}; } catch (err) { return {}; } };
    const stepsOf = (steps) => (Array.isArray(steps) ? steps : []).map((step) => (step && typeof step === "object" ? { text: String(step.text || ""), done: !!step.done }
        : { text: String(step || ""), done: false }));

    const modes = {
        // ---- the mode of a conversation ----

        agent() {
            const agents = (S().bootstrap && S().bootstrap.agents) || [];
            const id = (S().convo && S().convo.agentId) || S().agentId;
            return agents.find((one) => one.agentId === id) || assist.firstAgent(agents);
        },
        // the modes the user may choose: the conversation's (none for a chat's), else the picked agent's
        list() {
            const agent = modes.agent();
            const list = (S().convo && S().convo.modes) || (agent && agent.modes) || [];
            return Array.isArray(list) && list.length > 1 ? list : [];
        },
        now() { return (S().convo && S().convo.mode) || "manual"; },
        isAssist() { const agent = modes.agent(); return ((S().convo && S().convo.agentId) || (agent && agent.agentId) || "assist") === "assist"; },
        label(mode) {
            const labels = assist.labels;
            return mode === "plan" ? (modes.isAssist() ? labels.modePlanFirst : labels.modePlan) : mode === "auto" ? labels.modeAutoApprove : labels.modeManual;
        },
        note(mode) { return assist.labels[mode === "plan" ? "modePlanNote" : mode === "auto" ? "modeAutoNote" : "modeManualNote"]; },
        icon(mode) { return ICONS[mode] || ICONS.manual; },
        // Whether the run works in another mode than the one chosen: the choice holds from its next step.
        waitsForStep(convo) {
            const run = convo.activeRunId ? convo.runs[convo.activeRunId] : null;
            const works = run ? convo.runMode[convo.activeRunId] || run.mode : null;
            return !!works && works !== convo.mode;
        },
        // The mode shown is the conversation's on the server (modeTold). A choice is the user's until the server has it
        // (modeUnsent, modePosting), and belongs to the conversation it was made in: a new one keeps it for its first message.
        // modeSeq counts what is newer than a read of the conversation already asked for.
        // Auto-approve says what it is before its first use; `not` follows when the user would rather not.
        choose(mode, withNext, not) {
            const convo = S().convo;
            if (modes.list().indexOf(mode) < 0 || convo.mode === mode) return;
            if (mode === "auto" && assist.auto && !assist.auto.seen()) {
                assist.auto.explain(() => { if (S().convo === convo) { assist.auto.markSeen(); modes.choose(mode, withNext); } }, not);
                return;
            }
            convo.mode = mode;
            convo.modeSeq++;
            convo.modeUnsent = convo.modePosting || mode !== convo.modeTold;
            const says = assist.labels.mode + ": " + modes.label(mode) + ". " + modes.note(mode);
            S().announce = says + (modes.waitsForStep(convo) ? " (" + assist.labels.modeNextStep + ")" : "");
            if (!withNext) modes.tell(convo);
        },
        // the server's own word, from an answer to this tab
        said(convo, mode) {
            if (!mode) return;
            convo.modeSeq++;
            convo.modeTold = mode;
            if (!convo.modeUnsent && !convo.modePosting) convo.mode = mode;
        },
        // Another tab's choice was signaled: whether the conversation is to be read again. While this tab's own is on its way
        // it is read after that one's answer.
        heard(convo, mode) {
            if (convo.modePosting) { convo.modeHeard = true; return false; }
            return mode !== convo.mode;
        },
        next() {
            const list = modes.list();
            const after = (mode) => list[(list.indexOf(mode) + 1) % list.length];
            const next = after(modes.now());
            // not turned on, the keys go on past it
            if (list.length) modes.choose(next, false, () => modes.choose(after(next)));
        },
        // POST mode, one at a time: a choice made meanwhile follows with the latest, and a refusal puts the server's back.
        tell(convo) {
            if (!convo.modeUnsent || !convo.conversationId || convo.modePosting) return Promise.resolve();
            const { conversationId, mode, key } = convo;
            convo.modeUnsent = false;
            if (mode === convo.modeTold) return Promise.resolve();
            convo.modePosting = true;
            const here = () => convo.key === key;
            const done = () => {
                convo.modePosting = false;
                if (convo.modeHeard) assist.refresh();
                convo.modeHeard = false;
            };
            return assist.call("mode", { conversationId, mode }, "POST").then((json) => {
                if (!here()) return undefined;
                done();
                modes.said(convo, json.mode || mode);
                return modes.tell(convo);
            }, (err) => {
                if (!here()) return;
                done();
                convo.modeUnsent = false;
                modes.said(convo, convo.modeTold);
                S().error = err.errors;
                // a call that failed on its way may have been done
                assist.refresh();
            });
        },
        // a turn carries a choice the server does not have yet (the first message's, /plan <text>); one not sent keeps it for its Retry
        // (while an earlier choice is on its way it is told again after it, as either may arrive last)
        // any other says which mode it shows, and is refused when the conversation is in another (a tab that missed a change)
        toTurn(convo, params) {
            if (convo.modeUnsent) params.mode = convo.mode;
            else if (convo.conversationId) params.shownMode = convo.mode;
            convo.modeUnsent = convo.modeUnsent && convo.modePosting;
            return { mode: convo.mode, seq: convo.modeSeq };
        },
        // the answer's mode is the conversation's, unless this tab's user chose since
        turnAnswered(convo, params, json, at) {
            if (convo.modeSeq === at.seq) modes.said(convo, json.mode || params.mode);
            else if (json.mode || params.mode) convo.modeTold = json.mode || params.mode;
            if (json.runId && !json.queued) convo.runMode[String(json.runId)] = json.mode || at.mode;
            modes.tell(convo);
        },
        turnFailed(convo, params) {
            if (params.mode && params.mode === convo.mode && convo.modeTold !== convo.mode) convo.modeUnsent = true;
            modes.tell(convo);
        },

        // Shift+Tab in the composer. Answers whether it was the mode's: with a list open, or no modes, it moves back as everywhere.
        key(event, listOpen) {
            if (event.key !== "Tab" || !event.shiftKey || event.ctrlKey || event.altKey || event.metaKey || event.isComposing || listOpen || !modes.list().length) return false;
            event.preventDefault();
            modes.next();
            return true;
        },

        // ---- /plan and /mode ----

        commands: ["plan", "mode"],
        parse(name, arg) {
            const list = modes.list();
            if (!list.length) return { name, arg: "", error: assist.labels.modeNone };
            if (name === "plan") return list.indexOf("plan") >= 0 ? { name, arg } : { name, arg: "", error: list.join("|") };
            const mode = arg.toLowerCase();
            return list.indexOf(mode) >= 0 ? { name, arg: mode } : { name, arg: "", error: list.join("|") };
        },
        help() { const list = modes.list(); return list.length ? " " + assist.labels.modeHelp.replace("{modes}", list.join("|")) : ""; },
        run(command) {
            if (command.name === "mode") { modes.choose(command.arg); return null; }
            if (!command.arg) { modes.choose("plan"); return null; }
            modes.choose("plan", true);
            // one turn with its mode; a text not sent (too long, a file still uploading) leaves the choice to say alone
            const sent = assist.send(command.arg, command.typed);
            modes.tell(S().convo);
            return sent;
        },

        // ---- the store (pure: what GET conversation and the events say) ----

        snapshot(state, data, ctx) {
            const conversation = data.conversation || {};
            if (Array.isArray(conversation.modes)) state.modes = conversation.modes;
            // read before this tab's last choice or answer: that is newer
            const older = !!ctx && ctx.modeSeq !== undefined && ctx.modeSeq < state.modeSeq;
            if (conversation.mode && !state.modePosting && !older) {
                state.modeTold = conversation.mode;
                if (!state.modeUnsent) state.mode = conversation.mode;
            }
            // the plans the user has not decided, the oldest first, then the conversation's
            (data.openPlans || []).slice().reverse().forEach((plan) => modes.takePlan(state, plan));
            if (data.plan) modes.takePlan(state, data.plan);
            else if (data.plan === null) state.plan = null;
            Object.keys(state.results).forEach((id) => modes.markRefused(state.results[id]));
        },
        // Answers the effects of the event. A mode it names is the run's; the conversation's is read when it is another, as a later
        // choice may have passed the event.
        apply(state, runId, event) {
            const p = event.payload || {};
            const id = String(runId);
            const mode = event.type === "mode.changed" || event.type === "approval.decided" || event.type === "auto.stopped" ? p.mode : null;
            const fresh = !(Number(event.seq) <= (Number(state.floor[id]) || 0));
            if (assist.auto && assist.auto.apply(state, event, fresh) && !state.modeUnsent && !state.modePosting) modes.said(state, p.mode);
            if (mode) state.runMode[id] = mode;
            if (event.type === "tool.result") modes.markRefused(state.results[p.toolCallId]);
            // what a reload replays is older than the conversation as it was read
            if (!fresh) return [];
            const plan = event.type === "plan.update" ? p : event.type === "approval.requested" && p.plan ? Object.assign({ status: "presented" }, p.plan) : null;
            if (plan) modes.takePlan(state, plan);
            return mode && mode !== state.mode && !state.modeUnsent && !state.modePosting ? [{ kind: "refresh" }] : [];
        },
        // A plan as the server has it now, over what is known of it. The conversation's is the last one changed that no
        // newer one replaced.
        takePlan(state, plan) {
            const known = Object.assign({}, state.plans[plan.artifactId], plan, { steps: stepsOf(plan.steps) });
            state.plans[plan.artifactId] = known;
            if (known.status !== "superseded") state.plan = known;
            else if (state.plan && state.plan.artifactId === known.artifactId) state.plan = null;
        },
        // a write refused in Plan (the error code plan_mode) or denied by Auto-approve: not a failure, so not drawn as one
        markRefused(result) {
            const refused = result && result.isError && /^(?:Error: )?\{"error":\s*"(plan_mode|auto_denied)"/.exec(result.text || "");
            if (!refused) return;
            result.status = "denied";
            result.isError = false;
            result.planRefused = refused[1] === "plan_mode";
        },

        // ---- a plan and its card ----

        isPlanCard(card) { return !!card && (card.targetKind === "plan" || !!card.plan || /^plan \S+$/.test(card.targetName || "")); },
        artifactOf(card) { return String((card.plan && card.plan.artifactId) || card.targetName || "").replace(/^plan /, ""); },
        // the last card of a plan, by its tool call's place in the thread: a plan sent back has another when it is shown again
        lastCard(state, artifactId) {
            let found = null;
            const byCall = {};
            Object.keys(state.approvals).forEach((key) => {
                const card = state.approvals[key];
                if (!modes.isPlanCard(card) || modes.artifactOf(card) !== artifactId) return;
                byCall[card.toolCallId] = card;
                if (!found) found = card;
            });
            state.items.forEach((item) => item.parts.forEach((part) => { if (part.kind === "tool-call" && byCall[part.toolCallId]) found = byCall[part.toolCallId]; }));
            return found;
        },
        // What a card shows: {state, plan, tracked, canGoOn}. The state is pending, approved, completed, expired, sent-back,
        // superseded or failed. The plan is the card's own with what is known of it now (its steps' state: tracked); an
        // earlier card read from the server has none.
        of(state, card) {
            const artifactId = modes.artifactOf(card);
            const last = modes.lastCard(state, artifactId);
            const latest = !last || last.approvalId === card.approvalId;
            const known = latest ? state.plans[artifactId] || null : null;
            const own = card.plan ? Object.assign({}, card.plan, { steps: stepsOf(card.plan.steps) }) : null;
            const plan = known ? Object.assign({}, known, own, { steps: known.steps, file: known.file || (own && own.file) || null }) : own;
            const status = card.status || "pending";
            const approved = ["approved", "executing", "executed"].indexOf(status) >= 0;
            const name = approved ? (known && known.status === "done" ? "completed" : "approved")
                : !latest || (known && known.status === "superseded") ? "superseded" : status === "rejected" ? "sent-back" : status;
            return { state: name, plan, tracked: !!known && approved, canGoOn: (name === "expired" || name === "sent-back") && !!known && !state.activeRunId };
        },
        badge(state, card) {
            const labels = assist.labels;
            const name = modes.of(state, card).state;
            const text = { approved: labels.approved, completed: labels.planCompleted, expired: labels.expired, "sent-back": labels.planSentBack, superseded: labels.planSuperseded, failed: labels.errorTitle };
            return { label: text[name] || name, color: name === "approved" || name === "completed" ? "positive" : name === "failed" ? "negative" : "grey" };
        },
        // the approved plan being worked on, for the composer's line: {done, count, approvalId}
        progress(state) {
            const plan = state.plan;
            if (!plan || plan.status !== "approved" || !plan.steps.length) return null;
            const card = modes.lastCard(state, String(plan.artifactId));
            return { done: plan.steps.filter((step) => step.done).length, count: plan.steps.length, approvalId: card ? card.approvalId : null };
        },
        // What was tried before the plan was shown, each as its step's line and short result: the calls of its run that
        // keep nothing (present_plan's try, a service in the sim, specs in a scratch database).
        tried(state, card) {
            const out = [];
            for (const item of state.items) {
                if (item.runId !== card.runId) continue;
                for (const part of item.parts) {
                    if (part.kind !== "tool-call") continue;
                    if (part.toolCallId === card.toolCallId) return out;
                    const args = parsed(part.arguments);
                    const name = part.name === "run_tool" ? String(args.name || args.tool || "") : part.name;
                    if (TRIES.indexOf(name) < 0 && !(name === "present_plan" && args.action === "try")) continue;
                    const result = state.results[part.toolCallId];
                    out.push({ key: part.toolCallId, text: part.title || assist.stepTitle(part.name, part.arguments), brief: (result && result.brief) || "", failed: !!(result && result.isError) });
                }
            }
            return out;
        },
        // the plan as one document, to copy or keep: its text with what the text does not say
        document(plan) {
            const text = String(plan.text || "").trim();
            const steps = plan.steps.map((step) => step.text);
            const out = [];
            if (!/^# /.test(text)) out.push("# " + plan.title);
            if (plan.summary && text.indexOf(plan.summary) < 0) out.push(plan.summary);
            if (text) out.push(text);
            if (!steps.every((step) => text.indexOf(step) >= 0)) out.push(steps.map((step, at) => (at + 1) + ". " + step).join("\n"));
            return out.join("\n\n") + "\n";
        },
        // the files a write of Plan's own wrote, when its approval says so (the decision channel "mode", which has no card)
        filesOf(card) { return card && card.decisionChannel === "mode" ? String(card.targetName || "").split(", ").filter((file) => /\.md$/.test(file)) : []; },
        // A file in Dev AIDE's Workspace, for a user who has an agent of its pages; null for another.
        fileUrl(file) {
            const agents = (S().bootstrap && S().bootstrap.agents) || [];
            if (!file || !agents.some((agent) => agent.startPath === DEV_PATH)) return null;
            return ((assist.vm && assist.vm.linkBasePath) || "/qapps") + "/dev/Workspace?location=" + encodeURIComponent(file);
        },
        fileName(file) { return String(file || "").split("/").slice(-3).join("/"); }
    };
    assist.modes = modes;
    assist.commands.push(...modes.commands);

    // ---- the components ----

    const components = {};

    // The mode under the composer: a click goes to the next, the arrow lists them; beside it, that a choice waits for the
    // run's next step, and how far the approved plan is.
    components["m-assist-mode"] = {
        name: "mAssistMode",
        computed: {
            labels() { return assist.namedLabels(); },
            convo() { return S().convo; },
            mode() { return modes.now(); },
            options() { return modes.list().map((name) => ({ name, label: modes.label(name), note: modes.note(name), icon: modes.icon(name) })); },
            label() { return modes.label(this.mode); },
            icon() { return modes.icon(this.mode); },
            tip() { return modes.note(this.mode) + (this.mode === "auto" && this.judge ? " · " + this.judge.text : "") + " · " + this.labels.modeKeys; },
            // who judges in Auto-approve, with how it did in our test
            judge() { return (assist.auto && modes.list().indexOf("auto") >= 0 && assist.auto.judge()) || null; },
            judgeIcon() { return assist.auto.judgeIcon(this.judge); },
            waits() { return modes.waitsForStep(this.convo); },
            progress() { return modes.progress(this.convo); },
            progressText() { return this.labels.planProgress.replace("{done}", this.progress.done).replace("{count}", this.progress.count); }
        },
        methods: {
            next() { modes.next(); },
            choose(name) { modes.choose(name); },
            showPlan() { if (assist.threadVm && this.progress.approvalId) assist.threadVm.showApproval(this.progress.approvalId); }
        },
        template:
            '<div class="m-assist-mode-line row items-center" id="m-assist-mode" :data-mode="mode">' +
                '<span class="m-assist-mode" :class="\'m-assist-mode--\' + mode">' +
                    '<q-btn flat dense no-caps :icon="icon" :label="label" aria-keyshortcuts="Shift+Tab" :aria-label="labels.mode + \': \' + label + \'. \' + tip" data-assist-action="mode-next" @click="next">' +
                        '<q-tooltip>{{tip}}</q-tooltip></q-btn>' +
                    '<q-btn flat dense icon="sym_o_arrow_drop_up" :aria-label="labels.modeChoose" aria-haspopup="menu" data-assist-action="mode-menu">' +
                        '<q-menu anchor="top left" self="bottom left" max-width="300px"><q-list dense role="menu">' +
                            '<q-item v-for="option in options" :key="option.name" clickable v-close-popup role="menuitemradio" :aria-checked="option.name === mode ? \'true\' : \'false\'"' +
                                ' :active="option.name === mode" active-class="m-assist-mode-active" :data-assist-mode="option.name" @click="choose(option.name)">' +
                                '<q-item-section side><q-icon :name="option.icon" size="xs" :class="\'m-assist-mode--\' + option.name"></q-icon></q-item-section>' +
                                '<q-item-section><q-item-label>{{option.label}}</q-item-label><q-item-label caption>{{option.note}}</q-item-label>' +
                                    '<q-item-label v-if="option.name === \'auto\' && judge" caption lines="2" :title="judge.text" :data-assist-judge="judge.state"><q-icon :name="judgeIcon" size="xs"></q-icon> {{judge.name ? judge.name + \': \' : \'\'}}{{judge.short}}</q-item-label></q-item-section>' +
                                '<q-item-section side><q-icon v-if="option.name === mode" name="sym_o_check" size="xs"></q-icon></q-item-section></q-item>' +
                        '</q-list></q-menu></q-btn>' +
                '</span>' +
                '<span v-if="waits" class="text-caption m-muted q-ml-sm" data-assist-mode-waits>{{labels.modeNextStep}}</span>' +
                '<q-btn v-if="progress" flat dense no-caps icon="sym_o_checklist" class="q-ml-sm" :label="progressText" data-assist-action="plan-progress" @click="showPlan"></q-btn>' +
            '</div>'
    };

    // A plan's file: its name, a link to it in Dev AIDE where the user may open it.
    components["m-assist-plan-file"] = {
        name: "mAssistPlanFile",
        props: { file: String },
        computed: {
            url() { return modes.fileUrl(this.file); },
            short() { return modes.fileName(this.file); },
            label() { return assist.labels.planOpenFile; }
        },
        methods: {
            open(event) {
                if (event.ctrlKey || event.metaKey || event.shiftKey || event.button || !assist.vm || !assist.vm.setUrl) return;
                event.preventDefault();
                assist.vm.setUrl(this.url);
            }
        },
        template: '<a v-if="url" class="m-assist-plan-file" :href="url" :title="label + \': \' + file" :data-assist-plan-file="file" @click="open"><q-icon name="sym_o_description" size="xs"></q-icon>{{short}}</a>' +
            '<span v-else class="m-assist-plan-file" :title="file" :data-assist-plan-file="file"><q-icon name="sym_o_description" size="xs"></q-icon>{{short}}</span>'
    };

    // What the mode says of a step, under its line: that Plan refused the write, the plan file it wrote, or what Auto-approve
    // did with it.
    components["m-assist-step-mode"] = {
        name: "mAssistStepMode",
        props: { toolCallId: String, approval: Object },
        computed: {
            labels() { return assist.labels; },
            result() { return S().convo.results[this.toolCallId] || {}; },
            files() { return /^Deleted: /.test(this.result.text || "") ? [] : modes.filesOf(this.approval); }
        },
        template: '<div v-if="result.planRefused" class="m-assist-step-mode" data-assist-plan-refused>{{labels.modeRefused}}</div>' +
            '<div v-else-if="files.length" class="m-assist-step-mode"><m-assist-plan-file v-for="file in files" :key="file" :file="file"></m-assist-plan-file></div>' +
            '<m-assist-step-auto v-else-if="approval && (approval.auto || approval.once)" :approval="approval"></m-assist-step-auto>'
    };

    // The plan on its card, with its own buttons. While it waits: the plan as text, what was tried, the approvals the server
    // offers, Keep planning with what to change, and Edit for a plan in a file. Decided: its steps with their state, the text folded.
    components["m-assist-plan"] = {
        name: "mAssistPlan",
        props: { card: Object, pending: Boolean },
        data() { return { asking: false, feedback: "", editing: false, text: "", steps: "", open: null, all: false, error: "" }; },
        computed: {
            labels() { return assist.namedLabels(); },
            view() { return modes.of(S().convo, this.card); },
            state() { return this.view.state; },
            plan() { return this.view.plan; },
            busy() { return !!S().busy["approval:" + this.card.approvalId]; },
            next() {
                const next = (this.card.plan && this.card.plan.next) || [];
                return (next.length ? next : ["manual"]).map((mode) => ({ mode, label: mode === "auto" ? this.labels.planApproveAuto
                    : modes.isAssist() ? this.labels.planApproveManualAssist : this.labels.planApproveManual }));
            },
            body() { return this.plan ? String(this.plan.text || "").trim() : ""; },
            // what the text says already is not said twice while the plan waits; decided, its steps are its state
            summary() { return this.plan && this.plan.summary && !(this.pending && this.body.indexOf(this.plan.summary) >= 0) && (this.pending || !this.body) ? this.plan.summary : ""; },
            list() {
                if (!this.plan || this.state === "superseded") return [];
                return this.pending && this.plan.steps.every((step) => this.body.indexOf(step.text) >= 0) ? [] : this.plan.steps;
            },
            tracked() { return this.view.tracked; },
            textShown() { return !!this.body && !this.editing && (this.open === null ? this.pending : this.open); },
            long() { return this.body.length > 900; },
            tried() { return this.pending ? modes.tried(S().convo, this.card) : []; },
            editedSteps() { return this.steps.split("\n").map((step) => step.trim()).filter((step) => step); },
            actions() { return assist.responseActions(); },
            waits() { return this.pending && this.state === "pending"; }
        },
        methods: {
            plain,
            // a refusal (edits that are no plan) is said on the card, which stays open with them
            decide(decision, extra) {
                this.error = "";
                const convo = S().convo;
                const key = convo.key;
                return assist.decide(this.card, decision, extra).then((json) => {
                    if (!json) { this.error = S().error; S().error = ""; }
                    // approved, the conversation goes on in that mode
                    else if (extra.mode && convo.key === key && json.status !== "pending") modes.said(convo, extra.mode);
                    this.focusOn("");
                });
            },
            // The focus after a button that goes away: what took its place, else the card, so a keyboard user stays at it.
            // Never taken from where the user went meanwhile.
            focusOn(selector) {
                this.$nextTick(() => {
                    const el = this.$el;
                    const at = root.document && root.document.activeElement;
                    if (!el || !el.querySelector || (at && at !== root.document.body && !(selector && el.contains(at)))) return;
                    const next = (selector && el.querySelector(selector)) || el;
                    if (next.focus) next.focus({ preventScroll: next === el });
                });
            },
            approve(mode) {
                const extra = { mode };
                if (this.editing) {
                    const { title, summary, file } = this.card.arguments || this.card.plan;
                    extra.arguments = { title, summary, steps: this.editedSteps, text: this.text, file };
                }
                if (mode === "auto" && assist.auto) assist.auto.explain(() => this.decide("approve", extra));
                else this.decide("approve", extra);
            },
            keepPlanning() { this.decide("reject", { feedback: this.feedback }); },
            edit() {
                // the plan itself, where what is shown has marks for what is hidden
                const own = this.card.arguments || this.card.plan;
                this.text = own.text || "";
                this.steps = (this.card.arguments ? stepsOf(own.steps) : this.plan.steps).map((step) => step.text).join("\n");
                this.editing = true;
                this.focusOn('[data-assist-plan-edit="text"]');
            },
            discard() { this.editing = false; this.focusOn('[data-assist-action="plan-edit"]'); },
            stopAsking() { this.asking = false; this.focusOn('[data-assist-action="reject"]'); },
            // another than the conversation's last is named, so the agent takes that one
            goOn() {
                const last = S().convo.plan;
                assist.send(this.labels.planGoOn + (last && last.artifactId === this.plan.artifactId ? "" : ": " + this.plan.title));
            },
            copy() { if (root.navigator && root.navigator.clipboard) root.navigator.clipboard.writeText(modes.document(this.plan)); },
            keep(action) { assist.runResponseAction(action, modes.document(this.plan)); }
        },
        template:
            '<div class="m-assist-plan" tabindex="-1" data-assist-plan :data-state="state">' +
                '<div v-if="state === \'expired\'" class="text-caption q-mb-xs">{{labels.planExpiredNote}}</div>' +
                '<template v-if="plan">' +
                    '<m-assist-markdown v-if="summary" :text="summary" class="q-mb-xs" data-assist-plan-summary></m-assist-markdown>' +
                    '<ol v-if="list.length" class="m-assist-plan-steps" data-assist-plan-steps><li v-for="(step, at) in list" :key="at" :data-done="tracked ? (step.done ? \'true\' : \'false\') : undefined">' +
                        '<q-icon v-if="tracked" :name="step.done ? \'sym_o_check_circle\' : \'sym_o_radio_button_unchecked\'" size="xs" :class="step.done ? \'m-assist-plan-done\' : \'m-muted\'" :aria-label="step.done ? labels.planStepDone : labels.planStepOpen" role="img"></q-icon>' +
                        '<span v-else aria-hidden="true">{{at + 1}}.</span><span>{{plain(step.text)}}</span></li></ol>' +
                    '<div v-if="textShown" class="m-assist-plan-text" :class="{\'m-assist-plan-text--all\': all || !long}" tabindex="0" role="region" :aria-label="plan.title" data-assist-plan-text>' +
                        '<m-assist-markdown :text="body"></m-assist-markdown></div>' +
                    '<template v-if="editing">' +
                        '<q-input v-model="text" type="textarea" autogrow dense outlined stack-label :label="labels.planText" input-class="m-assist-plan-edit" class="q-mt-sm" data-assist-plan-edit="text"></q-input>' +
                        '<q-input v-model="steps" type="textarea" autogrow dense outlined stack-label :label="labels.planSteps" class="q-mt-sm" data-assist-plan-edit="steps"></q-input></template>' +
                    '<div class="row items-center q-gutter-x-xs">' +
                        '<q-btn v-if="textShown && long" flat dense no-caps size="sm" :icon="all ? \'sym_o_unfold_less\' : \'sym_o_unfold_more\'" :label="all ? labels.planShowLess : labels.planShowAll" data-assist-action="plan-all" @click="all = !all"></q-btn>' +
                        '<q-btn v-if="!pending && body" flat dense no-caps size="sm" :icon="textShown ? \'sym_o_expand_less\' : \'sym_o_expand_more\'" :label="textShown ? labels.planHide : labels.planShow" :aria-expanded="textShown ? \'true\' : \'false\'" data-assist-action="plan-show" @click="open = !textShown"></q-btn>' +
                        '<template v-if="!editing"><q-btn flat round dense size="sm" icon="sym_o_content_copy" :aria-label="labels.copy" data-assist-action="plan-copy" @click="copy"><q-tooltip>{{labels.copy}}</q-tooltip></q-btn>' +
                            '<q-btn v-for="action in actions" :key="action.key" flat round dense size="sm" :icon="action.icon || \'sym_o_bolt\'" :aria-label="action.label" :data-assist-response-action="action.key" @click="keep(action)"><q-tooltip>{{action.label}}</q-tooltip></q-btn></template>' +
                    '</div>' +
                    '<div v-if="plan.file" class="text-caption"><m-assist-plan-file :file="plan.file"></m-assist-plan-file></div>' +
                    '<div v-if="pending" class="text-caption m-muted q-mt-xs" data-assist-plan-tried>' +
                        '<template v-if="tried.length">{{labels.planTried}}:<div v-for="one in tried" :key="one.key" class="m-assist-plan-try"><q-icon :name="one.failed ? \'sym_o_error\' : \'sym_o_science\'" size="xs" :color="one.failed ? \'negative\' : undefined"></q-icon> {{one.text}}<template v-if="one.brief"> ({{one.brief}})</template></div></template>' +
                        '<template v-else>{{labels.planNotTried}}</template></div>' +
                '</template>' +
                '<div v-if="error" class="text-caption text-negative q-mt-xs" role="alert" data-assist-plan-error>{{error}}</div>' +
                '<template v-if="waits">' +
                    '<q-input v-if="asking" v-model="feedback" type="textarea" autogrow dense outlined autofocus :label="labels.planFeedback" class="q-mt-sm" data-assist-feedback></q-input>' +
                    '<div class="row q-gutter-xs q-mt-xs">' +
                        '<template v-if="!asking">' +
                            '<q-btn v-for="(choice, at) in next" :key="choice.mode" unelevated no-caps dense :color="at ? undefined : \'primary\'" :class="at ? \'m-btn-tonal\' : undefined" :label="choice.label" :loading="busy" :disable="editing && !editedSteps.length"' +
                                ' data-assist-action="approve" :data-mode="choice.mode" @click="approve(choice.mode)"></q-btn>' +
                            '<q-btn flat no-caps dense :label="labels.planKeep" :disable="busy" data-assist-action="reject" @click="asking = true"></q-btn>' +
                            '<q-btn v-if="plan && plan.file && !editing" flat no-caps dense :label="labels.planEdit" :disable="busy" data-assist-action="plan-edit" @click="edit"></q-btn>' +
                            '<q-btn v-if="editing" flat no-caps dense :label="labels.planDiscardEdits" :disable="busy" data-assist-action="plan-edit-discard" @click="discard"></q-btn>' +
                        '</template>' +
                        '<template v-else><q-btn unelevated no-caps dense color="primary" :label="labels.planKeep" :loading="busy" data-assist-action="reject-send" @click="keepPlanning"></q-btn>' +
                            '<q-btn flat no-caps dense :label="labels.cancel" :disable="busy" data-assist-action="reject-cancel" @click="stopAsking"></q-btn></template>' +
                    '</div></template>' +
                '<q-btn v-if="view.canGoOn" unelevated no-caps dense color="primary" class="q-mt-xs" :label="labels.planGoOn" data-assist-action="plan-go-on" @click="goOn"></q-btn>' +
            '</div>'
    };
    assist.approvalRenderers.plan = "m-assist-plan";
    assist.approvalCards.plan = { icon: "sym_o_map", badge: (card) => modes.badge(S().convo, card) };

    // Before WebrootVue.qvt.js its registry takes them; after it they are registered late on the running application.
    const qvt = moqui.qvt;
    const registry = moqui.qvtComponents = moqui.qvtComponents || {};
    Object.keys(components).forEach((name) => { if (qvt && qvt.registerLate) qvt.registerLate(name, components[name]); else registry[name] = components[name]; });
    Object.assign(assist.components, components);
})(globalThis);
