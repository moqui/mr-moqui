/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

/*
 * Talking with Assist in the drawer (moqui.assist.talk; docs/ai/Assist.md "Talking" is the contract): the microphone goes to the
 * server all the time, where a model that hears while it speaks answers, and hands what the user asks for to the agent.
 *   - the socket /assist/live: sound both ways, the voice's words as they are written, and its requests (ask), which this page
 *     sends as turns marked heard, so the modes, the approvals and what the agent sees are those of a typed one;
 *   - the voice stops as soon as the user speaks over it (stop), and is told when it was heard to its end (heard);
 *   - what was said besides the messages is in the thread (rowsOf): the server's lines, and those since it was read;
 *   - the line over the composer (m-assist-talk) says what goes on, with Mute.
 * On a screen opted out of AI the microphone's sound is not sent; silence is, so that the voice can still tell a result.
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

    // localized with the drawer's own when Assist starts (assist.localizeLabels)
    Object.assign(assist.labels, {
        talk: "Talk with Assist", talkStop: "Stop talking", talkLoading: "Getting ready to talk…", talkListening: "Listening: just speak",
        talkSpeaking: "Speaking: talk over it to stop it", talkWorking: "Working on it…", talkMuted: "Your microphone is muted", talkMute: "Mute", talkUnmute: "Unmute",
        talkNoMicrophone: "The microphone could not be opened", talkLost: "The connection of the conversation was lost", talkNoVoice: "The voice could not be made",
        talkOptedOut: "This screen is not shared with AI: your microphone is off", saidYou: "You said", saidVoice: "Said aloud"
    });

    // the conversation that goes on: {socket, mic, out, key, ready, reply, stopped, line (the one being written), last}
    let live = null;

    const talk = {
        // whether the server has a voice to talk with and this browser a microphone
        offered() {
            const nav = root.navigator;
            return !!(S().available && assist.features().live === true && moqui.speech && moqui.speech.microphone &&
                nav && nav.mediaDevices && nav.mediaDevices.getUserMedia && (root.AudioContext || root.webkitAudioContext));
        },
        toggle() { if (S().talk.on) talk.stop(); else talk.start(); },
        start() {
            if (live || !talk.offered()) return Promise.resolve(false);
            assist.stopListening();
            if (S().dictation.recording) assist.stopDictation();
            moqui.speech.stop();
            S().error = "";
            const mine = live = { socket: null, mic: null, out: null, key: S().convo.key, ready: false, reply: 0, stopped: 0, line: null, last: null };
            Object.assign(S().talk, { on: true, state: "loading", muted: false });
            // made by the user's press, or the browser would not play it
            mine.out = moqui.speech.player();
            return moqui.speech.microphone((samples) => talk.sound(mine, samples)).then((mic) => {
                if (live !== mine) { mic.stop(); return false; }
                mine.mic = mic;
                talk.connect(mine);
                return true;
            }, (err) => {
                console.info("Assist talking: no microphone", err);
                if (live === mine) talk.stop(assist.labels.talkNoMicrophone);
                return false;
            });
        },
        connect(mine) {
            const at = root.location;
            const socket = mine.socket = moqui.openSocket((at.protocol === "https:" ? "wss://" : "ws://") + at.host + "/assist/live");
            socket.binaryType = "arraybuffer";
            socket.onopen = () => talk.tell(mine, Object.assign({ type: "start", conversationId: S().convo.conversationId || undefined }, assist.besidePrivate()));
            socket.onmessage = (event) => {
                if (live !== mine) return;
                if (typeof event.data !== "string") { talk.speech(mine, event.data); return; }
                let message = null;
                try { message = JSON.parse(event.data); } catch (err) { return; }
                talk.on(mine, message);
            };
            socket.onclose = () => { if (live === mine) talk.stop(assist.labels.talkLost); };
        },
        tell(mine, message) { if (mine.socket && mine.socket.readyState === 1) mine.socket.send(JSON.stringify(message)); },
        // End it; `why` is shown.
        stop(why) {
            const mine = live;
            if (!mine) return;
            live = null;
            if (mine.mic) mine.mic.stop();
            if (mine.out) { mine.out.silence(); mine.out.close(); }
            clearTimeout(mine.heardTimer);
            if (mine.socket) { mine.socket.onclose = null; try { mine.socket.close(); } catch (err) { /* closed */ } }
            Object.assign(S().talk, { on: false, state: "off", muted: false });
            if (why) S().error = why;
            // its last words, as the server kept them
            if (mine.ready && S().convo.conversationId && S().convo.key === mine.key) assist.refresh();
        },
        mute() { S().talk.muted = !S().talk.muted; },
        optedOut() { return !!assist.pageAiOff(root.document); },

        // ---- sound ----

        sound(mine, samples) {
            if (live !== mine || !mine.ready || mine.socket.readyState !== 1) return;
            // another conversation is in the drawer: this one is over
            if (S().convo.key !== mine.key) { talk.stop(); return; }
            const off = talk.optedOut();
            if (S().talk.optedOut !== off) S().talk.optedOut = off;
            mine.socket.send(moqui.speech.pcm16(S().talk.muted || off ? new Float32Array(samples.length) : samples));
        },
        // a reply's number, then its sound
        speech(mine, data) {
            const view = new DataView(data);
            if (data.byteLength < 6 || view.getUint32(0, true) <= mine.stopped) return;
            const samples = new Float32Array((data.byteLength - 4) >> 1);
            for (let i = 0; i < samples.length; i++) samples[i] = view.getInt16(4 + i * 2, true) / 32768;
            mine.out.play(samples);
            S().talk.state = "speaking";
        },

        // ---- what the server says ----

        on(mine, message) {
            const state = S().talk;
            const reply = Number(message.reply) || 0;
            switch (message.type) {
                case "ready": mine.ready = true; state.state = "listening"; break;
                case "reply": talk.cut(mine); mine.reply = reply; mine.line = mine.last = talk.line("voice", ""); break;
                case "text": if (reply === mine.reply && mine.line) mine.line.text += String(message.delta || ""); break;
                case "written": if (reply === mine.reply) mine.line = null; break;
                case "said": talk.line("user", String(message.text || "")); break;
                case "stop":
                    mine.stopped = Math.max(mine.stopped, reply);
                    mine.out.silence();
                    if (reply === mine.reply) talk.cut(mine);
                    state.state = talk.resting();
                    break;
                // all of a reply's sound is here: the voice is told once it was played
                case "spoken":
                    if (reply <= mine.stopped) break;
                    clearTimeout(mine.heardTimer);
                    mine.heardTimer = setTimeout(() => {
                        if (live !== mine || reply <= mine.stopped) return;
                        talk.tell(mine, { type: "heard", reply });
                        if (reply === mine.reply) state.state = talk.resting();
                    }, mine.out.left() * 1000);
                    break;
                case "ask": talk.ask(mine, message); break;
                case "mute": S().error = assist.labels.talkNoVoice; break;
                case "end": talk.stop(message.reason === "left" ? "" : String(message.text || "")); break;
                default: break;
            }
        },
        resting() { return S().convo.activeRunId ? "working" : "listening"; },
        // A request of the user's, as the voice heard it: a turn of the drawer's, never a command of the composer's.
        ask(mine, message) {
            const call = message.call;
            const text = String(message.text || "").replace(/^[\s/]+/, "");
            const running = !!S().convo.activeRunId;
            if (message.kind === "cancel") {
                return Promise.resolve(running ? assist.stop() : null)
                    .then(() => talk.tell(mine, { type: "done", call, text: running ? "It is stopped." : "Nothing was running." }));
            }
            return Promise.resolve(running && message.kind === "interrupt" ? assist.stop() : null).then(() => {
                if (live !== mine) return null;
                S().talk.state = "working";
                const turn = assist.send(text, true, true);
                // what the voice answered to it already comes after it
                if (message.with && message.with === mine.reply && mine.last) mine.last.before = S().convo.items.length;
                return turn;
            }).then((json) => {
                if (json && json.runId) talk.tell(mine, { type: "asked", call, runId: json.runId });
                else {
                    talk.tell(mine, { type: "refused", call, text: S().error || "It could not be sent." });
                    if (live === mine) S().talk.state = "listening";
                }
            });
        },

        // ---- what was said, in the thread ----

        line(by, text) {
            const convo = S().convo;
            convo.saidNow.push({ id: assist.newId("s-"), by, text, before: convo.items.length });
            return convo.saidNow[convo.saidNow.length - 1];
        },
        // a reply not written to its end ends so, as the server keeps it
        cut(mine) {
            if (mine.line && mine.line.text.trim()) mine.line.text = mine.line.text.trim() + "…";
            mine.line = null;
        },
        // what the server has now is not shown twice: each of its lines takes the place of the first like it
        snapshot(state, data) {
            if (!Array.isArray(data.spoken)) return;
            const had = {};
            state.spoken.forEach((line) => { had[line.id] = true; });
            data.spoken.filter((line) => !had[line.id]).forEach((line) => {
                const at = state.saidNow.findIndex((now) => now.by === line.by && now.text.trim() === line.text);
                if (at >= 0) state.saidNow.splice(at, 1);
            });
            state.spoken = data.spoken;
        },
        // The lines as rows of the thread, each with the item it comes before.
        rowsOf(state) {
            const first = state.items.find((item) => item.seq !== null && item.seq !== undefined);
            const stored = state.spoken.filter((line) => !state.hasEarlier || !first || line.afterSeq >= first.seq).map((line) => {
                const next = state.items.findIndex((item) => !(item.seq !== null && item.seq !== undefined && item.seq <= line.afterSeq));
                return { key: "spoken:" + line.id, kind: "spoken", by: line.by, text: line.text, before: next < 0 ? state.items.length : next };
            });
            const now = state.saidNow.filter((line) => line.text.trim()).map((line) => ({ key: "spoken:" + line.id, kind: "spoken", by: line.by, text: line.text,
                before: Math.min(line.before, state.items.length) }));
            return stored.concat(now).sort((a, b) => a.before - b.before);
        }
    };
    assist.talk = talk;

    // ---- the line over the composer ----

    const components = {
        "m-assist-talk": {
            name: "mAssistTalk",
            computed: {
                labels() { return assist.labels; },
                state() { return S().talk; },
                said() {
                    const labels = this.labels;
                    if (this.state.state === "loading") return labels.talkLoading;
                    if (this.state.optedOut) return labels.talkOptedOut;
                    if (this.state.muted) return labels.talkMuted;
                    if (this.state.state === "speaking") return labels.talkSpeaking;
                    return S().convo.activeRunId || this.state.state === "working" ? labels.talkWorking : labels.talkListening;
                }
            },
            methods: { mute() { talk.mute(); } },
            template: '<div class="text-caption q-mb-xs row items-center no-wrap" id="m-assist-talking" :class="state.muted || state.optedOut ? \'text-negative\' : \'text-positive\'" :data-talk="state.state">' +
                '<q-spinner v-if="state.state === \'loading\'" size="14px" class="q-mr-xs"></q-spinner><q-icon v-else :name="state.muted || state.optedOut ? \'sym_o_mic_off\' : \'sym_o_graphic_eq\'" class="q-mr-xs"></q-icon>' +
                '<span class="col" role="status">{{said}}</span>' +
                '<q-btn v-if="state.state !== \'loading\'" flat dense no-caps size="sm" :label="state.muted ? labels.talkUnmute : labels.talkMute" :aria-pressed="state.muted ? \'true\' : \'false\'" data-assist-action="talk-mute" @click="mute"></q-btn></div>'
        }
    };

    // Before WebrootVue.qvt.js its registry takes them; after it they are registered late on the running application.
    const qvt = moqui.qvt;
    const registry = moqui.qvtComponents = moqui.qvtComponents || {};
    Object.keys(components).forEach((name) => { if (qvt && qvt.registerLate) qvt.registerLate(name, components[name]); else registry[name] = components[name]; });
    Object.assign(assist.components, components);
})(globalThis);
