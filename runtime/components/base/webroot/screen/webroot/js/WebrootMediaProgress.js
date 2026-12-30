/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

/*
 * Where a person is in a video, an audiobook or a book, sent to the server (docs/ui/Qvt-Client.md, A place that is kept): what the player
 * and a page with a reader have in common. WebrootVue.qvt.js has the first lines of moqui.mediaProgress and loads this file when a place is
 * first sent, or when some were kept here before a reload.
 *
 * One post is under way at a time, and of those that wait the newest of each thing, but the end of one always. Each says which device and when it was
 * by this browser's clock, so that the server knows one that comes twice or late, and the revision of the place that this page had read or written
 * when it was made: what the page reads while it waits says nothing of it.
 *
 * What was not sent for want of a connection is kept in localStorage, sealed as drafts are, one record of each tab, until it is sent. A sign-out
 * removes it, and another account's sign-in. In the desktop and phone apps, whose pages of all servers share one storage, it is in the page alone.
 */
(function (root) {
    "use strict";

    const moqui = root.moqui || (root.moqui = {});
    const progress = moqui.mediaProgress = moqui.mediaProgress || {};
    const L = (text, values) => moqui.t(text, values);
    const PREFIX = "moqui.mediaProgress.";
    // a page's spec makes them short
    const TIMES = progress.TIMES = { retryMs: 30000, askMs: 30000, lateMs: 10000 };
    const MOST = 200;

    // ---- this device ----

    const account = () => moqui.unsentOwner || (moqui.media && moqui.media.account) || "";
    const keyOf = (name) => moqui.scopedKey(PREFIX + account() + "/" + name);
    let made = "";
    // A key that this browser makes for itself, for the account, until a sign-out: its tabs are one device
    const deviceKey = progress.deviceKey = () => {
        const tab = moqui.tab ? moqui.tab.id : "";
        if (!account()) return tab;
        try {
            const kept = root.localStorage.getItem(keyOf("device"));
            if (kept) return kept;
            made = made || Array.from(root.crypto.getRandomValues(new Uint8Array(16)), (byte) => byte.toString(16).padStart(2, "0")).join("");
            root.localStorage.setItem(keyOf("device"), made);
            return made;
        } catch (err) { return made || tab; }
    };
    let lastAt = 0;
    /** What every request says of the device; savedAt rises, whatever the clock does */
    progress.device = () => {
        lastAt = Math.max(Date.now(), lastAt + 1);
        return { device: deviceKey(), deviceName: String((root.moquiDesktop && root.moquiDesktop.deviceName) || ""), at: lastAt };
    };

    // ---- what waits ----

    // by the key of a thing the revision of its place that this page last read or wrote; there once somebody read it, also when there is none
    const revisions = new Map();
    let waiting = [], sending = null, timer = 0, isStopped = false, hasKept = false;
    // Whether an error is one to wait for: no connection, a sign-in, too much at once, the server's own trouble
    const isLater = progress.isLater = (err) => !(err && err.status >= 400 && err.status < 500) || [401, 408, 425, 429].includes(err.status);
    // not once the person signed out or somebody else signed in, in any tab
    const isOver = () => isStopped || (!!moqui.unsentOwner && !moqui.keepsUnsent());

    /** The page read the place of a thing: with its revision, or none */
    progress.known = (key, revision) => { revisions.set(key, revision); };
    progress.knows = (key) => revisions.has(key);
    progress.revisionOf = (key) => revisions.get(key);
    progress.unknown = (key) => { revisions.delete(key); };
    /** Send a place: {key, path, parameters (page parameters), params, isEnd, isLeaving, onAnswer(json, params), onRefused(error)}. params.moved: the person went there on purpose */
    progress.send = ({ key, path, parameters, params, isEnd, isLeaving, onAnswer, onRefused }) => {
        if (isOver()) return;
        // those of the page as it is now, also when it is sent from another
        const one = { key, path, parameters: parameters || moqui.pageParametersFor(path), params: Object.assign({}, params, progress.device()), isEnd: !!isEnd, revision: revisions.get(key), onAnswer, onRefused };
        const old = waiting.findIndex((other) => other.key === key && !other.isEnd);
        if (old >= 0) { one.params.moved = !!(one.params.moved || waiting[old].params.moved); waiting.splice(old, 1); }
        waiting = waiting.concat(one).slice(-MOST);
        // while the connection is gone each is kept, as the page may be closed at any time
        if (timer || root.navigator.onLine === false) keep();
        if (isLeaving) progress.flush(); else if (!timer) sendNext();
    };
    const post = async (one, keepalive) => {
        const { revision } = one, stop = one.stop = new root.AbortController();
        let ends = 0, json = null;
        const late = new Promise((resolve, reject) => {
            stop.signal.addEventListener("abort", () => reject({ status: 0, aborted: true }));
            ends = root.setTimeout(() => stop.abort(), TIMES.askMs);
        });
        try {
            const waited = one.params.waited || Date.now() - one.params.at > TIMES.lateMs ? { waited: true } : {};
            json = (await Promise.race([moqui.request(one.path, { method: "POST", params: Object.assign({}, one.params, waited, revision != null ? { revision } : {}), pageParameters: one.parameters, keepalive, signal: stop.signal }), late])).json;
        } finally { root.clearTimeout(ends); }
        if (isOver()) return;
        // Of a place that was not taken the old revision stays, until the person says which it is to be (settle)
        if (json && json.revision != null && !json.conflict) revisions.set(one.key, json.revision);
        if (one.onAnswer) one.onAnswer(json || {}, one.params);
    };
    // Again later, unless a newer one of it waits. The person may be elsewhere by then, so it does not ask them
    const putBack = (one) => {
        if (isOver() || (!one.isEnd && waiting.some((other) => other.key === one.key))) return;
        one.params = Object.assign({}, one.params, { waited: true });
        waiting.unshift(one);
    };
    const wait = () => { root.clearTimeout(timer); timer = root.setTimeout(() => { timer = 0; sendNext(); }, TIMES.retryMs); };
    const sendNext = async () => {
        if (isOver()) { drop(); return; }
        if (sending) return;
        if (!waiting.length) { keep(); return; }
        const one = sending = waiting.shift();
        let isBack = false;
        try { await post(one); } catch (err) { isBack = isLater(err); if (!isBack && one.onRefused) one.onRefused(err); }
        if (sending !== one) return;
        sending = null;
        if (isBack) putBack(one);
        if (isBack && waiting.length) { wait(); keep(); } else sendNext();
    };
    /** What waits is sent now, each by a request that outlives the page */
    progress.flush = () => {
        if (isOver()) return;
        waiting.splice(0).forEach((one) => post(one, true).catch((err) => { if (!isLater(err)) return; putBack(one); if (waiting.length) { wait(); keep(); } }));
    };
    /** One that is under way is not waited for any more, but sent again */
    progress.free = () => { const one = sending; if (!one) return; sending = null; one.stop.abort(); putBack(one); sendNext(); };
    /** The person said which place it is to be, so the page goes on from that revision */
    progress.settle = (key, revision) => { if (revision != null) revisions.set(key, revision); };

    // ---- kept while there is no connection ----

    let turn = 0;
    const own = () => keyOf("tab." + (moqui.tab ? moqui.tab.id : ""));
    const mayKeep = () => !isStopped && moqui.keepsUnsent();
    const keep = async () => {
        const mine = ++turn;
        if (!mayKeep() || (!waiting.length && !hasKept)) return;
        try {
            if (!waiting.length) { hasKept = false; root.localStorage.removeItem(own()); return; }
            const name = own();
            const sealed = await moqui.sealUnsent(JSON.stringify(waiting.map(({ key, path, parameters, params, isEnd, revision }) => ({ key, path, parameters, params, isEnd, revision }))));
            // sent, changed or signed out while it was sealed
            if (mine !== turn || !mayKeep()) return;
            root.localStorage.setItem(name, sealed);
            hasKept = true;
        } catch (err) { /* no storage, or full: it waits in the page alone */ }
    };
    const keptKeys = () => { try { return moqui.storageKeys(root.localStorage, PREFIX + account() + "/tab."); } catch (err) { return []; } };
    /** Send what a page of this account could not, before it was closed. One that another tab sends too is one for the server */
    progress.restore = async () => {
        if (!mayKeep()) return;
        const names = keptKeys(), found = [];
        for (const name of names) {
            try { found.push(...JSON.parse(await moqui.openUnsent(root.localStorage.getItem(name)))); }
            catch (err) { if (!(err && (err.notThisKey || err instanceof SyntaxError))) names.splice(names.indexOf(name), 1, ""); }
        }
        if (!mayKeep()) return;
        const isPath = (path) => typeof path === "string" && /^\/(?!\/)/.test(path);
        found.filter((one) => one && one.params && isPath(one.path)).sort((a, b) => a.params.at - b.params.at).forEach((one) => {
            const newer = waiting.some((other) => other.key === one.key && other.params.at >= one.params.at);
            if (newer && !one.isEnd) return;
            if (!one.isEnd) waiting = waiting.filter((other) => other.key !== one.key || other.isEnd);
            waiting.push(Object.assign(one, { params: Object.assign({}, one.params, { waited: true }) }));
        });
        waiting.sort((a, b) => a.params.at - b.params.at);
        hasKept = true;
        await keep();
        names.filter((name) => name && name !== own()).forEach((name) => root.localStorage.removeItem(name));
        if (!timer) sendNext();
    };
    const drop = () => { waiting = []; sending = null; root.clearTimeout(timer); timer = 0; };
    /** A sign-out: nothing more is sent or kept */
    progress.stop = () => { isStopped = true; drop(); revisions.clear(); };

    if (root.addEventListener) {
        root.addEventListener("online", () => { if (!timer) return; root.clearTimeout(timer); timer = 0; sendNext(); });
        root.addEventListener("pagehide", () => progress.flush());
    }
    moqui.beforeLogoutHooks = moqui.beforeLogoutHooks || new Set();
    // after the player, which says where it was as it ends
    moqui.beforeLogoutHooks.add(() => root.setTimeout(progress.stop, 0));

    // ---- the question ----

    const h = root.Vue && root.Vue.h;
    /** "On your phone you were at chapter 7": to go there, or to stay. canGo: false where the page has no way there */
    const Ask = {
        name: "mMediaAsk",
        props: { text: { type: String, required: true }, canGo: { type: Boolean, default: true } },
        emits: ["go", "stay"],
        data: () => ({ from: null }),
        methods: {
            // the focus goes back to where it was before the question, or to what the page names
            done(event, name) {
                const from = this.from;
                this.$emit(name, { event, from: from && from.isConnected ? from : null });
            }
        },
        render() {
            const act = (text, name, more) => h(root.Vue.resolveComponent("q-btn"), Object.assign({ flat: true, noCaps: true, label: text, onClick: (event) => this.done(event, name) }, more));
            return h("div", { class: "m-media-ask", role: "group", "aria-label": L("Another place"), "data-media-conflict": "",
                onFocusin: (event) => { if (event.relatedTarget && !event.currentTarget.contains(event.relatedTarget)) this.from = event.relatedTarget; } }, [
                h("span", { class: "m-media-ask-text" }, this.text),
                h("span", { class: "row no-wrap" }, [this.canGo ? act(L("Go there"), "go", { color: "primary", "data-media-go-there": "" }) : null, act(L("Stay here"), "stay", { "data-media-stay-here": "" })])]);
        }
    };
    progress.components = { "m-media-ask": Ask };
})(typeof window !== "undefined" ? window : globalThis);
