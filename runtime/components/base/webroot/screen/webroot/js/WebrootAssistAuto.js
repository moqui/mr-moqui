/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

/*
 * Auto-approve in the drawer (moqui.assist.auto; docs/ai/Assist.md "Auto-approve" is the contract), the mode in which a
 * classifier approves, asks or denies each write:
 *   - what it is, which model judges and how that did in our test, said in a dialog the first time it is chosen on this device (by
 *     the chip, its menu, the keys, /mode or a plan's Approve, auto-approve), and again for another model;
 *   - the line under a step (m-assist-step-auto): a small "auto" mark with the reason on one it let through, the reason and
 *     Allow once on one it denied. A card it asks with shows the reason itself (m-assist-card);
 *   - the notice when its denials put the conversation back in Manual;
 *   - what a message says of itself: that the user wrote it, and what of it they pasted. One that says nothing (a button's) is
 *     not taken for their words.
 *
 * Loaded after WebrootAssistModes.js and before WebrootVue.qvt.js (qapps.xml). The store's part is pure and tested without a page.
 */
(function (root) {
    "use strict";

    const moqui = root.moqui;
    const assist = moqui && moqui.assist;
    const modes = assist && assist.modes;
    if (!modes) return;
    const S = () => assist.state;

    // localized with the drawer's own when Assist starts (assist.localizeLabels)
    Object.assign(assist.labels, {
        autoMark: "auto", autoAsks: "Auto-approve asks you", autoDenied: "Auto-approve denied it",
        autoAllowOnce: "Allow once", autoAllowOnceNote: "Lets exactly this call through, one time", autoAllowed: "You allowed it once",
        autoStoppedRow: "Auto-approve is off again after {count} denials in a row. Each change asks you.",
        autoStoppedAll: "Auto-approve is off again after {count} denials. Each change asks you.",
        autoTitle: "Turn on Auto-approve?", autoTurnOn: "Turn on",
        autoIntro: "A model then checks each change {name} wants to make, in your place:",
        autoRuns: "What you asked for and can be undone is done at once, with an \"auto\" mark on its step.",
        autoWorktree: "Edits and commits in the conversation's own worktree are done unchecked, as nothing there is live.",
        autoAsksOn: "Some changes still ask you: landing that work in the main tree, shells, pushes, deletions, configuration and permissions, and whatever is unclear.",
        autoDenies: "What looks harmful is denied. You can allow that one call once.",
        autoWords: "It goes by what you write yourself, so say what you want done and what not. What you paste does not count.",
        autoLimits: "It is a convenience and not a guard: it can let through more than you meant. Commit first, and look at what it changed. "
            + "It turns itself off after several denials, and a new conversation starts in Manual."
    });

    const SEEN = "moqui.assist.autoSeen";
    const storage = () => { try { return root.localStorage || null; } catch (err) { return null; } };
    const PASTES = 50;
    const JUDGES = 20;
    const JUDGE_ICONS = { passed: "sym_o_verified", failed: "sym_o_warning", earlier: "sym_o_history", untested: "sym_o_help", none: "sym_o_block" };

    const auto = {
        // ---- the first use ----

        // The model that judges here, by the agent and the tier the user picked: {modelId, name, state, short, text}, the words the
        // server's. Any model may judge; the state (passed, failed, earlier, untested, none) only tells how well.
        judge() {
            const agent = modes.agent() || {};
            const tier = S().tier;
            return (tier && agent.judgeByTier && agent.judgeByTier[tier]) || agent.judge || null;
        },
        judgeIcon(judge) { return JUDGE_ICONS[judge && judge.state] || JUDGE_ICONS.untested; },
        // the judges the user was told of on this device
        told() {
            const store = storage();
            try { const told = JSON.parse((store && store.getItem(SEEN)) || "[]"); return Array.isArray(told) ? told : []; } catch (err) { return []; }
        },
        judgeId() { const judge = auto.judge(); return (judge && judge.modelId) || "-"; },
        seen() { return auto.told().indexOf(auto.judgeId()) >= 0; },
        markSeen() {
            const store = storage();
            const told = auto.told().filter((id) => id !== auto.judgeId()).concat(auto.judgeId()).slice(-JUDGES);
            try { if (store) store.setItem(SEEN, JSON.stringify(told)); } catch (err) { /* asked again */ }
        },
        // another tier, so maybe another judge, in a conversation that is in the mode: said now, and Manual when they would rather not
        tierPicked() {
            if (modes.now() !== "auto" || auto.seen()) return;
            const convo = S().convo;
            auto.explain(() => {}, () => { if (S().convo === convo) modes.choose("manual"); });
        },
        // Says what it is before the first use: `go` on the user's yes, `not` on anything else. Where no dialog can be shown it goes on.
        explain(go, not) {
            const vm = moqui.webrootVue;
            const open = vm && vm.$q && vm.$q.dialog ? (o) => vm.$q.dialog(o) : root.Quasar && root.Quasar.Dialog ? (o) => root.Quasar.Dialog.create(o) : null;
            if (auto.seen() || !open) { go(); return; }
            const labels = assist.namedLabels();
            const esc = (text) => String(text).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
            const items = [labels.autoRuns, labels.autoWorktree, labels.autoAsksOn, labels.autoDenies, labels.autoWords].map((text) => "<li>" + esc(text) + "</li>").join("");
            const judge = auto.judge();
            const judged = judge ? '<p data-assist-auto-judge="' + esc(judge.state) + '">' + esc(judge.text) + ".</p>" : "";
            open({ title: esc(labels.autoTitle), html: true, message: "<div data-assist-auto-intro>" + esc(labels.autoIntro) + "<ul>" + items + "</ul>" + judged + esc(labels.autoLimits) + "</div>",
                ok: { label: labels.autoTurnOn, color: "primary", unelevated: true, noCaps: true }, cancel: { label: labels.cancel, flat: true, noCaps: true } })
                .onOk(() => { auto.markSeen(); go(); }).onCancel(() => { if (not) not(); });
        },

        // ---- what a message says of itself ----

        // text that came into the composer and was not typed there: pasted, dropped, a suggested prompt
        pasted(text) {
            const value = String(text || "");
            if (value.trim()) S().pasted = (S().pasted || []).concat(value).slice(-PASTES);
        },
        // An earlier message put back in the composer: its own pastes, or all of it where what was pasted is not known any more.
        recalled(item, text) { S().pasted = item.typed && item.pasted ? item.pasted.slice() : [text]; },
        // those of `pastes` that are in `text` still, a line of one counted
        pastesIn(text, pastes) {
            const lines = (value) => value.split(/\r\n|\r|\n/).map((line) => line.trim()).filter((line) => line);
            const own = lines(text);
            return (pastes || []).filter((value) => text.indexOf(value.trim()) >= 0
                || lines(value).some((line) => own.indexOf(line) >= 0 || (line.length >= 12 && text.indexOf(line) >= 0)));
        },
        // the composer's own; none is kept for the next message
        takePasted(text) {
            const left = auto.pastesIn(text, S().pasted);
            S().pasted = [];
            return left;
        },
        // the text a paste or a drop puts in a card's field
        pastedBy(event) {
            const data = event && (event.clipboardData || event.dataTransfer);
            const text = data && data.getData ? String(data.getData("text/plain") || "") : "";
            return text.trim() ? [text] : [];
        },
        // an answer or a rejection: what of its texts came by a paste (`pastes`, the card's own)
        toCard(params, pastes) {
            const texts = [params.text, params.feedback].concat(Object.values(params.values || {}));
            const pasted = auto.pastesIn(texts.filter((text) => typeof text === "string").join("\n"), pastes);
            return pasted.length ? Object.assign({}, params, { pasted }) : params;
        },
        // The turn's own marks. They stay on the item, so a message sent again after a failure has them too.
        toTurn(item, params) {
            if (!item || !item.typed) return;
            if (!item.pasted) item.pasted = auto.takePasted(params.text);
            params.typed = true;
            if (item.heard) params.heard = true;
            if (item.pasted.length) params.pasted = item.pasted;
        },
        // a queued message edited in its place
        toEdit(params) {
            if (params.op !== "edit") return params;
            const pasted = auto.takePasted(params.text);
            return Object.assign({}, params, { typed: true }, pasted.length ? { pasted } : {});
        },

        // ---- the store (pure: what the events say) ----

        // Answers whether the event ended the mode.
        apply(state, event, fresh) {
            const p = event.payload || {};
            if (event.type === "approval.decided") {
                const card = state.approvals[p.approvalId];
                if (card && p.auto) card.auto = p.auto;
                if (card && p.once) card.once = true;
            }
            if (event.type !== "auto.stopped" || !fresh) return false;
            const text = auto.stoppedText(p);
            state.notes.push({ key: "note:auto:" + event.seq, text });
            S().announce = text;
            return true;
        },
        stoppedText(p) { return assist.labels[p.inRow ? "autoStoppedRow" : "autoStoppedAll"].replace("{count}", p.denials); },
        // how Auto-approve decided a call by itself: "approve", "deny" or null
        decided(approval) {
            const made = approval && approval.decisionChannel === "auto" && approval.auto;
            return made && (made.decision === "approve" || made.decision === "deny") ? made.decision : null;
        },

        // ---- Allow once ----

        // Lets exactly the denied call through, once: the server tells the agent to make it again, which is a turn.
        allowOnce(approval) {
            const convo = S().convo;
            const key = "allow:" + approval.approvalId;
            if (S().busy[key] || approval.allowedOnce) return Promise.resolve(null);
            S().busy = Object.assign({}, S().busy, { [key]: true });
            const params = { approvalId: approval.approvalId, clientMessageId: assist.newId("m-"), clientId: assist.clientId, shownMode: convo.mode,
                contextVersion: convo.contextVersion, state: assist.currentPageState() };
            return assist.call("allowOnce", params, "POST").then((json) => {
                approval.allowedOnce = true;
                if (S().convo !== convo) return json;
                assist.turnAnswered(convo, params.clientMessageId, json, assist.ctx());
                assist.refresh();
                assist.ensureStream();
                return json;
            }, (err) => { S().error = err.errors; auto.changed(err); return null; }).finally(() => { S().busy = Object.assign({}, S().busy, { [key]: false }); });
        },
        // a message refused as the page shows another mode than the conversation's: read again, so the user sees which
        changed(err) { if (err && err.json && err.json.code === "mode_changed") assist.refresh(); }
    };
    assist.auto = auto;

    // ---- the components ----

    const components = {};

    // What Auto-approve did with a step, under its line.
    components["m-assist-step-auto"] = {
        name: "mAssistStepAuto",
        props: { approval: Object },
        computed: {
            labels() { return assist.labels; },
            decided() { return auto.decided(this.approval); },
            reason() { return (this.approval.auto && this.approval.auto.reason) || ""; },
            rule() { return (this.approval.auto && this.approval.auto.rule) || ""; },
            busy() { return !!S().busy["allow:" + this.approval.approvalId]; }
        },
        methods: { allow() { auto.allowOnce(this.approval); } },
        template: '<div v-if="decided === \'approve\'" class="m-assist-step-mode" data-assist-auto="approve"><span class="m-assist-auto-mark" :title="rule">{{labels.autoMark}}</span> {{reason}}</div>' +
            '<div v-else-if="decided === \'deny\'" class="m-assist-step-mode" data-assist-auto="deny">{{labels.autoDenied}}: {{reason}}' +
                ' <span v-if="approval.allowedOnce" class="m-muted" data-assist-auto-allowed>{{labels.autoAllowed}}</span>' +
                '<q-btn v-else flat dense no-caps size="sm" :label="labels.autoAllowOnce" :loading="busy" data-assist-action="allow-once" @click="allow"><q-tooltip>{{labels.autoAllowOnceNote}}</q-tooltip></q-btn></div>' +
            '<div v-else-if="approval.once" class="m-assist-step-mode" data-assist-auto="once">{{labels.autoAllowed}}</div>'
    };

    // Before WebrootVue.qvt.js its registry takes them; after it they are registered late on the running application.
    const qvt = moqui.qvt;
    const registry = moqui.qvtComponents = moqui.qvtComponents || {};
    Object.keys(components).forEach((name) => { if (qvt && qvt.registerLate) qvt.registerLate(name, components[name]); else registry[name] = components[name]; });
    Object.assign(assist.components, components);
})(globalThis);
