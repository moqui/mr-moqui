/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

/*
 * Private conversations in the drawer (moqui.assist.privacy; docs/ai/Assist.md "Private conversations" is the contract): the
 * user keeps a conversation out of analysis, and it is deleted a few days after its last message.
 *   - the lock in the header (m-assist-private): what private does, said before it is chosen, and the button that makes the
 *     conversation private or takes that back. Chosen before the first message it goes with that;
 *   - the line under the header while it is private (m-assist-private-line): when it is deleted and, with no local model, the
 *     model elsewhere it goes to;
 *   - what dictation, reading aloud and a text action say of it (beside), so that the server sends none of it elsewhere.
 *
 * Loaded after WebrootAssist.js and before WebrootVue.qvt.js (qapps.xml).
 */
// hemp: webroot:outline/AssistDrawer
(function (root) {
    "use strict";

    const moqui = root.moqui;
    const assist = moqui && moqui.assist;
    if (!assist) return;
    const S = () => assist.state;
    const DAY = 86400000;

    // localized with the drawer's own when Assist starts (assist.localizeLabels)
    Object.assign(assist.labels, {
        privateMake: "Make private", privateTakeBack: "Take private back",
        privateTitle: "Private conversation", privateIs: "This conversation is private",
        privateAnalysis: "It is kept out of analysis and evaluations, and leaves no memories, lessons or skills.",
        privateDeletes: "It is deleted {days} days after its last message.", privateStays: "It is not deleted by itself: this server keeps private conversations.",
        privateLocal: "It goes to models on this server only.",
        privateGoesTo: "No local model can answer, so it goes to {model} at {endpoint}, which is not on this server.",
        privateAsks: "Each call to another system asks you first.",
        privateSent: "What was already sent to a model elsewhere stays there.",
        privateAudit: "An administrator may open it only for a reason they state, and you are told who and why.",
        privateMayAudit: "A conversation that is not private may be read by a self audit, which reports on the system and names nobody.",
        privateLastAudit: "The last one was on {date}.",
        privateMemories: "What you asked to remember here before stays in Memory, where you can forget it: {count}.",
        privateLessons: "Your lessons that an administrator approved stay for everyone: {count}.",
        privateBackNote: "Taken back, what was said here still goes to local models only, unless it already went elsewhere.",
        privateTakenBack: "This conversation is no longer private", privateLine: "Private, deleted {date}", privateLineKept: "Private", privateOut: "goes to {model}"
    });

    const fill = (text, values) => Object.keys(values).reduce((out, key) => out.split("{" + key + "}").join(String(values[key])), String(text || ""));

    const privacy = {
        // What is known of the conversation: {on, offered, days, since, deleteAfter, goesTo, keeps}. One not begun is as the picked
        // agent's would be, and private when that was chosen for it.
        of(convo) {
            if (convo.conversationId) return convo.privacy || { on: false, offered: false };
            const agents = (S().bootstrap && S().bootstrap.agents) || [];
            const agent = agents.find((one) => one.agentId === (convo.agentId || S().agentId)) || assist.firstAgent(agents);
            return Object.assign({ on: !!convo.privateNew, offered: !!(agent && agent.private) }, agent && agent.private);
        },
        // the days from now, before a message is sent
        deleteAfter(state) { return state.deleteAfter || (state.days > 0 ? Date.now() + state.days * DAY : null); },

        choose(on) {
            const convo = S().convo;
            if (!convo.conversationId) { convo.privateNew = on; privacy.say(on); return Promise.resolve(); }
            if (convo.privatePosting) return Promise.resolve();
            const key = convo.key;
            convo.privatePosting = true;
            return assist.call("private", { conversationId: convo.conversationId, private: on }, "POST").then((json) => {
                if (convo.key !== key) return;
                convo.privatePosting = false;
                convo.privacy = json.private;
                privacy.say(on);
            }, (err) => {
                if (convo.key !== key) return;
                convo.privatePosting = false;
                S().error = err.errors;
                // a call that failed on its way may have been done
                assist.refresh();
            });
        },
        say(on) { S().announce = on ? assist.labels.privateIs : assist.labels.privateTakenBack; },

        // ---- the store ----

        // a read asked for before this tab's own choice was answered is older than that
        snapshot(state, data) {
            if (!state.privatePosting) state.privacy = (data.conversation && data.conversation.private) || null;
            state.privateNew = false;
        },
        // the first message carries the choice, and the place its user was shown
        toTurn(convo, params) {
            if (convo.conversationId || !convo.privateNew) return;
            const goesTo = privacy.of(convo).goesTo;
            params.private = true;
            if (goesTo) params.privateTold = goesTo.told;
        },
        turnAnswered(convo, params) {
            if (!params.private) return;
            const shown = privacy.of({ agentId: params.agentId, privateNew: true });
            convo.privacy = Object.assign({}, shown, { since: Date.now(), deleteAfter: privacy.deleteAfter(shown) });
            convo.privateNew = false;
        },
        // another tab's choice
        heard(convo, state) { if (state && !convo.privatePosting) convo.privacy = state; },

        // ---- beside the conversation ----

        // What a call with words of a private conversation says of it; null for one that is not.
        beside() {
            const convo = S().convo;
            const state = privacy.of(convo);
            if (!state.on) return null;
            if (convo.conversationId) return { conversationId: convo.conversationId };
            return Object.assign({ private: true }, state.goesTo ? { privateTold: state.goesTo.told } : {});
        },

        // ---- what is said ----

        facts(state, begun) {
            const labels = assist.labels;
            const goesTo = state.goesTo;
            const keeps = state.keeps || {};
            const kept = [[labels.privateMemories, keeps.memories], [labels.privateLessons, keeps.lessons]]
                .filter((one) => one[1] > 0).map((one) => fill(one[0], { count: one[1] }));
            const audited = ((S().bootstrap && S().bootstrap.features) || {}).lastAudit;
            const mayAudit = labels.privateMayAudit + (audited ? " " + fill(labels.privateLastAudit, { date: new Date(audited).toLocaleDateString() }) : "");
            return [labels.privateAnalysis, state.days > 0 ? fill(labels.privateDeletes, { days: state.days }) : labels.privateStays,
                goesTo ? fill(labels.privateGoesTo, goesTo) : labels.privateLocal, labels.privateAsks]
                .concat(kept, begun && !state.on ? [labels.privateSent] : [], [labels.privateAudit], begun && state.on ? [labels.privateBackNote] : [], state.on ? [] : [mayAudit]);
        },
        line(state) {
            const labels = assist.labels;
            const at = privacy.deleteAfter(state);
            return (at ? fill(labels.privateLine, { date: new Date(at).toLocaleDateString() }) : labels.privateLineKept) +
                (state.goesTo ? " · " + fill(labels.privateOut, state.goesTo) : "");
        }
    };
    assist.privacy = privacy;

    // ---- the components ----

    const components = {};

    components["m-assist-private"] = {
        name: "mAssistPrivate",
        computed: {
            labels() { return assist.labels; },
            convo() { return S().convo; },
            state() { return privacy.of(this.convo); },
            facts() { return privacy.facts(this.state, !!this.convo.conversationId); }
        },
        methods: { choose() { privacy.choose(!this.state.on); } },
        template: '<q-btn v-if="state.offered" flat round dense :icon="state.on ? \'sym_o_lock\' : \'sym_o_lock_open\'" id="m-assist-private" :class="{\'text-primary\': state.on}"' +
                ' :aria-label="state.on ? labels.privateIs : labels.privateMake" :data-assist-private="state.on ? \'on\' : \'off\'" :loading="!!convo.privatePosting"><q-tooltip>{{state.on ? labels.privateIs : labels.privateMake}}</q-tooltip>' +
                '<q-menu anchor="bottom right" self="top right"><div class="q-pa-sm m-assist-private-menu" id="m-assist-private-menu">' +
                    '<div class="text-subtitle2">{{state.on ? labels.privateIs : labels.privateTitle}}</div>' +
                    '<ul><li v-for="(fact, index) in facts" :key="index">{{fact}}</li></ul>' +
                    '<div class="row justify-end"><q-btn v-close-popup flat dense no-caps color="primary" :label="state.on ? labels.privateTakeBack : labels.privateMake"' +
                        ' id="m-assist-private-choose" @click="choose"></q-btn></div>' +
                '</div></q-menu></q-btn>'
    };

    components["m-assist-private-line"] = {
        name: "mAssistPrivateLine",
        computed: {
            state() { return privacy.of(S().convo); },
            line() { return privacy.line(this.state); }
        },
        template: '<div v-if="state.on" class="row items-center no-wrap q-px-sm q-pb-xs text-caption" id="m-assist-private-line">' +
            '<q-icon name="sym_o_lock" size="xs" class="q-mr-xs"></q-icon><span class="col">{{line}}</span></div>'
    };

    // Before WebrootVue.qvt.js its registry takes them; after it they are registered late on the running application.
    const qvt = moqui.qvt;
    const registry = moqui.qvtComponents = moqui.qvtComponents || {};
    Object.keys(components).forEach((name) => { if (qvt && qvt.registerLate) qvt.registerLate(name, components[name]); else registry[name] = components[name]; });
    Object.assign(assist.components, components);
})(globalThis);
