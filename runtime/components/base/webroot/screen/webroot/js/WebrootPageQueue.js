/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

/*
 * Changes that a person makes in a page and that wait there for a network (docs/ui/Qvt-Client.md, Changes that wait): the Done of a chore, the
 * marks of a shopping list. WebrootVue.qvt.js has the first lines of moqui.pageQueue and the component m-queued, and loads this file by ready():
 * for a page that uses it, and as the shell starts when something was kept.
 *
 * A change has the record it is of, a key for what is done to it, its transition and values, the page parameters of its page, a clientRef by which
 * the server takes it once, and pressedDate. The changes of one record go in the order they were made, one change at a time, and only one tab of
 * the browser sends. One that was sent once may have arrived, though no answer came, so it is never changed: until then a second one with its key may
 * take its place or be joined with it. The server's refusal stays with its words, until Retry or Discard, and holds up nothing.
 *
 * Each is an entry of its own in localStorage, sealed as drafts are (moqui.sealUnsent), until the server has it. A sign-out removes them and asks
 * first; another account's sign-in removes them too. In the desktop and phone apps, whose pages of all servers share one storage, and where the
 * storage takes nothing more, a change is in the page alone, which asks before it is left.
 */
(function (root) {
    "use strict";

    const moqui = root.moqui || (root.moqui = {});
    const queue = moqui.pageQueue = moqui.pageQueue || {};
    const L = (text, values) => moqui.t(text, values);
    // when one is tried again (chat's own times), how long the server may take, after how long a page says that it is being sent, and the turn of a
    // tab where the browser has no locks. A page's spec makes them short
    const TIMES = queue.TIMES = { retryMs: [2000, 5000, 15000, 60000], askMs: 30000, slowMs: 1000, turnMs: 75000, lookMs: 1000, settleMs: 50 };
    const MOST = 200, BYTES = 64 * 1024;
    // not under the prefix of the changes, which are counted by it
    const TURN = "moqui.pageQueueTurn";
    const newKey = () => Array.from(root.crypto.getRandomValues(new Uint8Array(12)), (byte) => byte.toString(16).padStart(2, "0")).join("");
    const me = newKey();
    const copy = (value) => JSON.parse(JSON.stringify(value === undefined ? null : value));

    // ---- whose, and where it is kept ----

    let isStopped = false;
    const account = () => moqui.unsentOwner || "";
    // the app keeps what waits by itself (moquiDesktop), and has no kind for these: they are in the page alone
    const isHosted = () => !!(moqui.hostOutbox() || moqui.drafts.host());
    // the person signed out or somebody else signed in, in any tab. Not where there is no storage to tell it by
    const isOver = () => {
        if (isStopped) return true;
        if (!account()) return false;
        try { const user = root.localStorage.getItem(moqui.scopedKey(moqui.UNSENT_USER)); return user !== null && user !== account(); } catch (err) { return false; }
    };
    const mayKeep = () => !isStopped && !isHosted() && moqui.keepsUnsent();
    const keyOf = (clientRef) => moqui.scopedKey(moqui.UNSENT_CHANGES + account() + "/" + clientRef);
    // The locks that the tabs of this browser share, which a page over plain http does not have
    queue.locks = () => (root.navigator && root.navigator.locks) || null;
    const lockName = (what) => moqui.scopedKey("moqui.pageQueue." + account() + "." + what);

    // ---- what waits ----

    // clientRef to {item, text}: text is the entry as the storage has it, null for one that is in this page alone
    const entries = new Map();
    // pressed and on their way into the storage, and those that were one too many or too large, which are in this page until Retry or Discard
    let coming = [], over = [];
    let sending = "", isSlow = false, isHeld = false, signIns = 0, backAt = 0;
    // pressed in this page just now, and about to be tried: the person looks at it. Not one that has to wait
    const fresh = new Set();
    // the names and functions of pages (register), and what shows a record now (watch)
    const handlers = new Map(), shown = new Set();
    const state = queue.state = queue.state || (root.Vue && root.Vue.shallowReactive ? root.Vue.shallowReactive({ items: [] }) : { items: [] });

    const isRefused = (item) => !!(item.error || item.parts);
    const inOrder = (items) => items.sort((a, b) => a.at - b.at || (a.clientRef < b.clientRef ? -1 : 1));
    const kept = () => inOrder(Array.from(entries.values(), (one) => one.item));
    // clientRef to who hears once what became of a press: arrived, refused, or that it waits (later, held)
    const hearing = new Map();
    const tried = (clientRef, kind) => { const fn = hearing.get(clientRef); hearing.delete(clientRef); if (fn) fn(kind); };
    // those that had their turn and wait now
    const settle = () => fresh.forEach((clientRef) => { if (coming.some((item) => item.clientRef === clientRef)) return; fresh.delete(clientRef); tried(clientRef, "later"); });
    const isGoing = (item) => fresh.has(item.clientRef) && mayGo();
    const stateOf = (item) => (isRefused(item) ? "refused" : item.clientRef === sending || isGoing(item) ? "sending" : isHeld ? "held" : "waiting");
    // what a page is told of a change: one that was refused in parts is one for each part, with the values of the whole
    const viewsOf = (item) => {
        const { clientRef, record, key, by, words, pressedDate, isSent } = item;
        const view = { clientRef, part: "", record, key, by, words, pressedDate, isSent: !!isSent, values: item.params, state: stateOf(item), error: item.error || "",
            isSlow: item.clientRef === sending ? isSlow : isGoing(item) && Date.now() - pressedDate >= TIMES.slowMs, isAnswered: item.status > 0, // the server's own trouble, or what is no answer of the transition, maybe for ever: it may be given up, though it may have arrived
            mayDiscard: isRefused(item) || (!!item.hadTrouble && item.clientRef !== sending) };
        return item.parts ? item.parts.map((part) => Object.assign({}, view, { part: part.clientRef, error: part.words })) : [view];
    };
    /** What waits or was refused for a record, in the order it was made: [{clientRef, part, key, words, values, state, error, pressedDate, isSent, mayDiscard}]. A template that asks is drawn again as it changes */
    queue.waiting = (record) => [].concat(...state.items.filter((item) => item.record === String(record)).map(viewsOf));
    const tell = (record) => {
        state.items = kept().concat(coming.filter((item) => !entries.has(item.clientRef)), over);
        shown.forEach((one) => { if (!one.fn || (record && one.record !== record)) return; try { one.fn(queue.waiting(one.record)); } catch (err) { console.error("a page was not told of what waits", err); } });
    };
    /** fn(what waits) for a record that the page shows, from now on; answers the function that ends it. Who shows a record so is told of a refusal at its row, and is drawn again after an answer */
    queue.watch = (record, fn, vm) => follow({ record: String(record), fn, vm });
    // state.shows: read by what is drawn by the records that have a row (queue.rest)
    const follow = (one) => {
        const told = () => { state.shows = (state.shows || 0) + 1; };
        shown.add(one);
        told();
        return () => { shown.delete(one); told(); };
    };
    /** What waits or was refused of the pages with this name (by) for records that the page shows no row of, as waiting() has it: what was pressed for them is done by somebody else since, or theirs no more */
    queue.rest = (by) => {
        const records = state.shows ? Array.from(shown, (one) => one.record) : [];
        return [].concat(...state.items.filter((item) => item.by === String(by) && !records.includes(item.record)).map(viewsOf));
    };
    /** The functions of a page by a name, which what waits keeps: {join(first, second), words(values), answered(change, json), refused(change)}. Answers the function that takes them back */
    queue.register = (name, given) => { handlers.set(name, given || {}); return () => { if (handlers.get(name) === given) handlers.delete(name); }; };
    const handled = (item, name, ...args) => {
        const given = handlers.get(item.by);
        if (!given || typeof given[name] !== "function") return undefined;
        try { return given[name](...args); } catch (err) { console.error("pageQueue " + item.by + "." + name + " failed", err); return undefined; }
    };

    // ---- one change of what is kept at a time ----

    let turn = Promise.resolve();
    // in this page, and in the browser where it has locks: without them two tabs that change one entry at once may both be sent, which the server's
    // clientRef and that of the second make harmless
    const inTurn = (fn) => {
        const locks = mayKeep() ? queue.locks() : null;
        const next = turn.then(() => (locks ? locks.request(lockName("change"), fn) : fn()));
        turn = next.catch(() => null);
        return next;
    };
    const drop = () => { entries.clear(); coming = []; over = []; fresh.clear(); hearing.clear(); toDraw = null; root.clearTimeout(timer); tell(); };
    const isPath = (path) => typeof path === "string" && /^\/(?![/\\])/.test(path);
    const isItem = (item, clientRef) => moqui.isPlainObject(item) && item.clientRef === clientRef && isPath(item.path) && typeof item.record === "string" && moqui.isPlainObject(item.params) && Number.isFinite(item.at);
    // What the storage has now, also what another tab put there, changed or took out
    const read = async () => {
        if (isOver()) { drop(); return; }
        if (!mayKeep()) return;
        const start = keyOf(""), found = new Map();
        moqui.storageKeys(root.localStorage, moqui.UNSENT_CHANGES + account() + "/").forEach((name) => found.set(name.slice(start.length), root.localStorage.getItem(name)));
        for (const [clientRef, one] of entries) if (one.text !== null && !found.has(clientRef)) entries.delete(clientRef);
        for (const [clientRef, text] of found) {
            const mine = entries.get(clientRef);
            if (text === null || (mine && mine.text === text)) continue;
            try {
                const item = JSON.parse(await moqui.openUnsent(text));
                if (!isItem(item, clientRef)) throw new SyntaxError("not a change");
                if (!mayKeep()) return;
                entries.set(clientRef, { item, text });
            } catch (err) {
                // nobody can read it. For want of the key alone (IndexedDB failed) it stays for the next time
                if (err && (err.notThisKey || err instanceof SyntaxError) && root.localStorage.getItem(keyOf(clientRef)) === text) root.localStorage.removeItem(keyOf(clientRef));
            }
        }
    };
    const write = async (item) => {
        const one = entries.get(item.clientRef) || { text: null };
        one.item = item;
        entries.set(item.clientRef, one);
        if (!mayKeep()) return;
        try {
            const text = await moqui.sealUnsent(JSON.stringify(item));
            // signed out while it was sealed
            if (!mayKeep()) return;
            root.localStorage.setItem(keyOf(item.clientRef), text);
            one.text = text;
        } catch (err) {
            // what is there says less than is so, as that it was never sent: the page alone has it then, and asks before it is left
            if (one.text !== null) { one.text = null; root.localStorage.removeItem(keyOf(item.clientRef)); }
            console.info("a change that waits is not kept in the browser's storage", err);
        }
    };
    const erase = (clientRef) => {
        entries.delete(clientRef);
        if (mayKeep()) root.localStorage.removeItem(keyOf(clientRef));
    };
    /** What is in this page alone, and goes with it */
    queue.unkept = () => (isOver() ? [] : kept().filter((item) => entries.get(item.clientRef).text === null).concat(coming.filter((item) => !entries.has(item.clientRef)), over));

    // ---- a change is made ----

    const fits = (item) => new root.TextEncoder().encode(JSON.stringify(item)).length <= BYTES;
    // one that is not taken: its row says why, in this page
    const tooMuch = (item, error) => {
        over = over.filter((other) => other.record !== item.record || other.key !== item.key).concat(Object.assign({}, item, { error })).slice(-20);
        fresh.delete(item.clientRef);
        hearing.delete(item.clientRef);
        return { clientRef: item.clientRef, refused: error };
    };
    const TOO_MANY = () => L("Too many changes wait already. Try it again once they are sent.");
    const SIGNED_OUT = () => L("You are signed out. Sign in again, and then try again here.");
    const TOO_LARGE = () => L("This is too large to wait for a network.");
    // whether two are of one transition, for the same household
    const isSamePlace = (one, other) => one.path === other.path && JSON.stringify(Object.entries(one.parameters || {}).sort()) === JSON.stringify(Object.entries(other.parameters || {}).sort());
    const place = async (given, second) => {
        await read();
        if (isOver()) return { clientRef: given.clientRef, refused: SIGNED_OUT() };
        const others = kept().filter((item) => item.record === given.record && !isRefused(item));
        const same = others.filter((item) => !item.isSent && item.by === given.by && item.key === given.key && isSamePlace(item, given));
        let item = given, gone = [];
        if (second === "replace") gone = same;
        // only with the last of its record, as what was made between the two would lose its place
        else if (second === "join" && same.length && same[same.length - 1] === others[others.length - 1]) {
            const first = same[same.length - 1];
            const values = handled(item, "join", copy(first.params), copy(item.params));
            const joined = values ? Object.assign({}, item, { params: copy(values), words: handled(item, "words", values) || item.words }) : null;
            if (joined && fits(joined)) { item = joined; gone = [first]; }
        }
        if (entries.size - gone.length >= MOST) return tooMuch(item, TOO_MANY());
        // after all that is there, whatever the clock does
        item = Object.assign({}, item, { at: Math.max(Date.now(), ...kept().map((other) => other.at + 1)) });
        await write(item);
        gone.forEach((other) => erase(other.clientRef));
        return { clientRef: item.clientRef };
    };
    const put = (item, second) => {
        coming.push(item);
        fresh.add(item.clientRef);
        tell(item.record);
        root.setTimeout(() => tell(item.record), TIMES.slowMs + 10);
        const isPlaced = () => { coming = coming.filter((other) => other !== item); tell(item.record); };
        return inTurn(() => place(item, second)).then((made) => { isPlaced(); run(); return made; }, (err) => { isPlaced(); throw err; });
    };
    // the page that the change is made in, for Open after a refusal
    const pageLink = () => { const vm = moqui.webrootVue; return vm && vm.currentLinkUrl ? moqui.withPageParameters(vm.currentLinkUrl) : ""; };
    /**
     * A change that goes to the server, now or once it can: {by, record, key, path, parameters, params, second, words}. second: what one does with the
     * same key, transition and page parameters while the first was never sent: add (as it is without), replace or join. Answers {clientRef} once it is kept, and refused, in words, where it cannot be.
     */
    queue.send = ({ by, record, key, path, parameters, params, second, words, link, pressedDate, onTried }) => {
        // all the page has, as moqui.request sends them: the names that the root of path declares may not be known yet, and the server takes no others
        if (!record || !key || !isPath(path)) return Promise.reject(new TypeError("A change has a record, a key and the path of its transition"));
        const item = { clientRef: newKey(), by: String(by || ""), record: String(record), key: String(key), path, parameters: Object.assign({}, parameters || moqui.pageParameters),
            params: copy(params || {}), words: String(words || ""), link: link === undefined ? pageLink() : link, pressedDate: pressedDate || Date.now(), at: Date.now(), attempts: 0, nextDate: 0 };
        // what an act of Assist's causes only reads (moqui.actLoad): nothing of it is left here to be sent without its mark
        const refused = moqui.actLoad ? L("Only you can do this") : isOver() ? SIGNED_OUT() : "";
        if (refused) return Promise.resolve({ clientRef: item.clientRef, refused });
        if (!fits(item)) { const made = tooMuch(item, TOO_LARGE()); tell(item.record); return Promise.resolve(made); }
        if (onTried) hearing.set(item.clientRef, onTried);
        return put(item, second);
    };
    /** Takes back one that was never sent: true, or false when it may have arrived */
    queue.take = (clientRef) => inTurn(async () => {
        await read();
        const one = entries.get(clientRef);
        if (!one || one.item.isSent) return false;
        erase(clientRef);
        fresh.delete(clientRef);
        return true;
    }).then((isTaken) => { tell(); return isTaken; });
    // One that was refused for want of a recent sign-in asks for it before it goes again. Not at once if there is one: a sign-in elsewhere (SSO) leaves
    // the page, and the person presses Retry again as they come back
    let isAsking = false;
    const confirmed = async (clientRef) => {
        const one = entries.get(clientRef);
        if (!one || !one.item.isReauth || !moqui.reauth) return true;
        if (isAsking) return false;
        isAsking = true;
        try { await moqui.reauth.ensure(); return true; } catch (err) { return false; } finally { isAsking = false; }
    };
    /** One that was refused is sent again as it was, all of it also when a part was refused: the server answers what it did before as before */
    queue.retry = async (clientRef) => {
        const large = over.find((item) => item.clientRef === clientRef);
        if (large) {
            const { error, ...item } = large;
            over = over.filter((other) => other !== large);
            if (!fits(item)) { tooMuch(item, TOO_LARGE()); tell(); return false; }
            return put(item).then((made) => !made.refused);
        }
        if (!(await confirmed(clientRef))) return false;
        return inTurn(async () => {
            await read();
            const one = entries.get(clientRef);
            if (!one || !isRefused(one.item)) return false;
            const { error, parts, status, isReauth, ...item } = one.item;
            await write(Object.assign(item, { attempts: 0, nextDate: 0 }));
            fresh.add(clientRef);
            return true;
        }).then((isAgain) => { tell(); run(); return isAgain; });
    };
    /** One that was refused is given up, or the part of it that was; also one that has trouble with its answer (mayDiscard), which may have arrived */
    queue.discard = (clientRef, part) => inTurn(async () => {
        await read();
        over = over.filter((item) => item.clientRef !== clientRef);
        const item = entries.has(clientRef) ? entries.get(clientRef).item : null;
        if (!item || !viewsOf(item)[0].mayDiscard) return;
        const parts = part && item.parts ? item.parts.filter((one) => one.clientRef !== part) : [];
        if (parts.length) await write(Object.assign({}, item, { parts, discarded: (item.discarded || []).concat(part) }));
        else erase(clientRef);
    }).then(() => { tell(); run(); });

    // ---- it is sent ----

    const wordsOf = (json) => {
        const text = (one) => (moqui.isPlainObject(one) ? String(one.message || "") : String(one == null ? "" : one));
        return moqui.isPlainObject(json) ? [].concat(json.errors || [], json.validationErrors || []).map(text).filter(Boolean).join(" ").trim().slice(0, 1000) : "";
    };
    // Whether a good status is of the transition, and not of what stands between (the sign-in of a wifi, a proxy's page). A transition answers JSON or nothing,
    // or it sends a text or a file, which always has a Content-Disposition; another text is of no transition
    const isAnswer = ({ text, json, headers }) => {
        if (json !== undefined || !String(text || "").trim() || (headers && headers.get("Content-Disposition"))) return true;
        if (!moqui.isJsonAnswer(headers)) return false;
        // true, or a number
        try { JSON.parse(text); return true; } catch (err) { return false; }
    };
    // later: no answer, too much at once, the server's own trouble. held: until the person signed in again
    const kindOf = (answer) => {
        const { status, json } = answer, code = Number(status) || 0;
        if (code >= 200 && code < 300) return !isAnswer(answer) ? "later" : wordsOf(json) ? "refused" : "arrived";
        if (!code || code >= 500 || [408, 425, 429].includes(code)) return "later";
        return code === 401 || (code === 403 && !wordsOf(json)) ? "held" : "refused";
    };
    // a value of several is sent as JSON text
    const isDeep = (value) => moqui.isPlainObject(value) || (Array.isArray(value) && value.some((one) => one !== null && typeof one === "object"));
    const wireOf = ({ params, clientRef, pressedDate, discarded }) => Object.assign(Object.fromEntries(Object.entries(params).map(([name, value]) => [name, isDeep(value) ? JSON.stringify(value) : value])),
        { clientRef, pressedDate: String(pressedDate) }, discarded ? { discardedRefs: JSON.stringify(discarded) } : {});
    const ask = async (item) => {
        const stop = new root.AbortController(), ends = root.setTimeout(() => stop.abort(), TIMES.askMs);
        stopping = stop;
        try {
            return await moqui.request(item.path, { method: "POST", params: wireOf(item), pageParameters: item.parameters, signal: stop.signal });
        } catch (err) { return err && err.status !== undefined ? err : { status: 0, error: err }; } finally { root.clearTimeout(ends); stopping = null; }
    };
    let stopping = null;
    const mayGo = () => !isHeld && !isOver() && !(root.navigator && root.navigator.onLine === false);
    const longest = () => Math.max(...TIMES.retryMs);
    // Not one that was tried before the connection came back, or at a time that is still to come: the clock was set back
    const isWaiting = (item, now) => item.nextDate > now && item.nextDate - now <= longest() && item.triedDate <= now && !(item.triedDate < backAt);
    // With no connection, or too much at once, all wait for the one that was tried; with trouble of its own only what is behind it in its record
    const due = (now) => {
        const items = kept().filter((item) => !isRefused(item));
        const heads = items.filter((item, at) => items.findIndex((other) => other.record === item.record) === at);
        const all = items.filter((item) => item.isOff && isWaiting(item, now)).map((item) => item.nextDate);
        return { one: all.length ? null : heads.find((item) => !isWaiting(item, now)), at: Math.min(...(all.length ? [Math.max(...all)] : heads.map((item) => (isWaiting(item, now) ? item.nextDate : now)))) };
    };
    // The next to send, which is kept as sent before it goes: from here on nothing changes it
    const next = () => inTurn(async () => {
        await read();
        for (const [, one] of entries) if (one.text === null) await write(one.item);
        const now = Date.now(), { one } = due(now);
        if (!one || !mayGo()) return null;
        const item = Object.assign({}, one, { isSent: true, triedDate: now });
        await write(item);
        return item;
    });
    const deliver = async (item) => {
        const { clientRef, record } = item, isFresh = fresh.delete(clientRef), vm = isFresh ? moqui.webrootVue : null;
        sending = clientRef;
        isSlow = false;
        tell(record);
        const slow = root.setTimeout(() => { isSlow = true; tell(record); }, TIMES.slowMs);
        if (vm) vm.loading++;
        const before = signIns, answer = await ask(item);
        if (vm) vm.loading = Math.max(0, vm.loading - 1);
        root.clearTimeout(slow);
        sending = "";
        if (isOver()) { drop(); return; }
        // one that was asked before the person signed in again says nothing of now
        const said = kindOf(answer), kind = said === "held" && before !== signIns ? "later" : said, json = moqui.isPlainObject(answer.json) ? answer.json : {};
        const parts = kind === "arrived" && Array.isArray(json.refusedList) ? json.refusedList.filter((part) => moqui.isPlainObject(part) && part.clientRef && !(item.discarded || []).includes(String(part.clientRef)))
            .map((part) => ({ clientRef: String(part.clientRef), words: String(part.words || L("The server did not take it.")).slice(0, 1000) })) : [];
        const error = kind === "refused" ? wordsOf(answer.json) || L("The server did not take it.") : "";
        const isReauth = kind === "refused" && !!answer.headers && answer.headers.get("X-Moqui-Reauth") === "required";
        if (kind === "held") isHeld = true;
        await inTurn(async () => {
            await read();
            // the person took the whole storage away, or another tab had its answer
            if (!entries.has(clientRef)) return;
            if (parts.length) await write(Object.assign({}, item, { parts }));
            else if (kind === "arrived") erase(clientRef);
            else if (kind === "refused") await write(Object.assign({}, item, { error }, isReauth ? { isReauth } : {}));
            else if (kind === "later") {
                const attempts = item.attempts + 1, { retryMs } = TIMES;
                // the server's own answer, or none that is of it
                const status = moqui.unreachable(answer) || answer.status < 300 ? 0 : answer.status;
                const isTrouble = !moqui.unreachable(answer) && (answer.status >= 500 || (answer.status >= 200 && answer.status < 300));
                await write(Object.assign({}, item, { attempts, status, hadTrouble: item.hadTrouble || isTrouble, isOff: !(status >= 500), nextDate: Date.now() + retryMs[Math.min(attempts, retryMs.length) - 1] }));
            }
        });
        tell(record);
        tried(clientRef, parts.length ? "refused" : kind);
        if (kind === "arrived") { arrived(item, json, isFresh); if (channel) channel.postMessage({ account: account(), arrived: { clientRef, by: item.by, record, key: item.key } }); }
        if (parts.length || error) refused(Object.assign({}, item, parts.length ? { parts } : { error }));
        // the person just pressed it: the shell asks for the password again, as after any other press
        if (kind === "held" && isFresh && answer.status === 401 && moqui.handleAjaxError) moqui.handleAjaxError(answer);
    };

    // by its row, or by what the page has for those without one (m-queued-rest)
    const isShownBy = (one, item) => one.record === item.record || (!!one.by && one.by === item.by);
    // The pages that show a record of which something arrived are drawn again, once for all that went at a time
    let toDraw = null;
    const arrived = (item, json, isFresh) => {
        const isDrawn = handled(item, "answered", json ? viewsOf(item)[0] : item, json) === true;
        const at = Array.from(shown).filter((one) => isShownBy(one, item));
        if (isDrawn) return;
        if (json && moqui.notifyMessages && json.messageInfos) moqui.notifyMessages(json.messageInfos);
        if (at.length) toDraw = (isFresh && (at.find((one) => one.vm) || {}).vm) || toDraw || {};
    };
    const draw = () => {
        const from = toDraw;
        toDraw = null;
        if (!from || !moqui.inPlace || !moqui.webrootVue) return;
        // by itself, later, it closes no dialog that the person opened meanwhile
        moqui.inPlace.reload(from.$root && !(from.$ && from.$.isUnmounted) ? from : { $root: moqui.webrootVue });
    };
    // Told at its row where the record is shown, else as a notice with the way to its page
    const refused = (item) => {
        const views = viewsOf(item);
        const isTold = views.map((view) => handled(item, "refused", view) === true).every(Boolean);
        if (isTold || !moqui.notifyMessages || Array.from(shown).some((one) => isShownBy(one, item))) return;
        const why = Array.from(new Set(views.map((view) => view.error)));
        moqui.notifyMessages([Object.assign({ type: "warning", message: L("Not sent: {reason}", { reason: (item.words ? item.words + ". " : "") + why.slice(0, 3).join(" ") + (why.length > 3 ? " …" : "") }) },
            item.link ? { link: item.link } : {})]);
    };

    // One tab at a time sends. Without the browser's locks the tab whose turn it is says so in the storage, again and again until it is done: a tab
    // that was closed in between holds the others up for as long as one turn. Two that take it in the same moment are no harm, as above.
    const pause = (ms) => new Promise((resolve) => { root.setTimeout(resolve, ms); });
    const inSendTurn = async (fn) => {
        if (!mayKeep()) return fn();
        const locks = queue.locks();
        if (locks) return locks.request(lockName("send"), fn);
        const name = moqui.scopedKey(TURN);
        const whose = () => { const [tab, until] = String(root.localStorage.getItem(name) || "").split(" "); return Number(until) > Date.now() && Number(until) <= Date.now() + TIMES.turnMs ? tab : ""; };
        const hold = () => root.localStorage.setItem(name, me + " " + (Date.now() + TIMES.turnMs));
        while (mayKeep()) {
            if (!whose()) { try { hold(); } catch (err) { return fn(); } await pause(TIMES.settleMs); }
            if (whose() === me) break;
            await pause(TIMES.lookMs);
        }
        const holding = root.setInterval(() => { if (mayKeep()) hold(); }, TIMES.turnMs / 4);
        try { return await fn(); } finally { root.clearInterval(holding); if (whose() === me) root.localStorage.removeItem(name); }
    };

    let timer = 0, isRunning = false, isAgain = false, isFailed = false;
    const run = () => {
        if (isRunning) { isAgain = true; return; }
        root.clearTimeout(timer);
        if (!mayGo() || !kept().some((item) => !isRefused(item))) { settle(); tell(); return; }
        isRunning = true;
        isAgain = isFailed = false;
        inSendTurn(async () => { for (let item = await next(); item; item = await next()) await deliver(item); })
            .catch((err) => { isFailed = true; console.warn("what waits was not sent now", err); })
            .finally(() => { isRunning = false; draw(); if (isAgain && !isFailed) { run(); return; } settle(); tell(); wait(); });
    };
    // by a timer until the next is due; without a connection until the browser has one
    const wait = () => {
        root.clearTimeout(timer);
        if (!mayGo()) return;
        const { at } = due(Date.now());
        if (Number.isFinite(at)) timer = root.setTimeout(run, Math.min(longest(), Math.max(isFailed ? TIMES.retryMs[1] : 50, at - Date.now())));
    };
    /** Read what is kept and send what is due. isBack: the connection is there again, so all of it is */
    queue.start = (isBack) => {
        if (isBack) backAt = Date.now();
        return inTurn(read).then(() => { tell(); run(); });
    };
    /** The person signed in again, here or in another tab (isTold) */
    queue.signedIn = (isTold) => {
        if (!isTold && channel) channel.postMessage({ account: account(), signedIn: true });
        isHeld = false;
        signIns++;
        return queue.start();
    };
    /** A sign-out: nothing more is sent or kept */
    queue.stop = () => { isStopped = true; if (stopping) stopping.abort(); drop(); };

    const channel = root.BroadcastChannel ? new root.BroadcastChannel(moqui.scopedKey("moqui.pageQueue")) : null;
    // What another tab's change did is there: the page that shows its record reads it. Its answer stays there
    if (channel) channel.onmessage = ({ data }) => {
        if (!data || data.account !== account() || isOver() || isHosted()) return;
        if (data.signedIn) queue.signedIn(true);
        else if (data.arrived) { arrived(data.arrived, null); if (!isRunning) draw(); }
    };
    if (root.addEventListener) {
        root.addEventListener("online", () => queue.start(true));
        root.addEventListener("offline", () => tell());
        root.addEventListener("storage", (event) => {
            if (isHosted()) return;
            if (event.key === null || event.key.startsWith(keyOf("")) || event.key === moqui.scopedKey(moqui.UNSENT_USER)) queue.start();
        });
        root.addEventListener("beforeunload", (event) => { if (queue.unkept().length) event.preventDefault(); });
    }
    moqui.onConnection((isOffline) => { if (!isOffline) queue.start(true); });
    moqui.beforeLogoutHooks = moqui.beforeLogoutHooks || new Set();
    moqui.beforeLogoutHooks.add(() => queue.stop());

    // ---- the buttons of a screen (m-queued) ----

    // The words of a button, without its icon's name
    const buttonWords = (button) => {
        if (!button) return "";
        // an icon is text of its font: that of q-btn's own is beside the .block, and a link's (ScreenQvt.js) in it
        const block = (button.querySelector(".block") || button).cloneNode(true);
        block.querySelectorAll(".q-icon").forEach((icon) => icon.remove());
        const text = button.getAttribute("aria-label") || block.textContent || button.value || "";
        return text.replace(/\s+/g, " ").trim();
    };
    /**
     * What a form in m-queued was pressed for: its transition is the key. The same again, while the first has no answer, is no second one.
     * onTried(kind) once: arrived, refused, or later or held for one that waits
     */
    queue.press = ({ record, by, second, label }, { by: button, target, formData }, onTried = () => null) => {
        const params = {};
        Array.from(formData.entries()).filter(([name]) => !["moquiSessionToken", "moquiFormName"].includes(name)).forEach(([name, value]) => { params[name] = name in params ? [].concat(params[name], value) : value; });
        const key = target.replace(/\?.*$/, "").split("/").pop();
        // a key that the page makes anew each time it is drawn says nothing of what is done
        const isOf = (values) => JSON.stringify(Object.entries(values).filter(([name]) => !moqui.isOneTime(name)));
        const parameters = Object.assign({}, moqui.pageParameters);
        const last = state.items.filter((item) => item.record === record && !isRefused(item)).pop();
        if (last && last.key === key && isSamePlace(last, { path: target, parameters }) && isOf(last.params) === isOf(params)) { onTried("later"); return Promise.resolve({ clientRef: last.clientRef }); }
        return queue.send({ by, record, key, path: target, parameters, params, second, words: [label, buttonWords(button)].filter(Boolean).join(": "), onTried }).then((made) => {
            if (made.refused) onTried("refused");
            // one that no row has
            if (made.refused && !over.some((item) => item.clientRef === made.clientRef)) moqui.notifyMessages(null, made.refused);
            return made;
        });
    };
    const h = root.Vue && root.Vue.h;
    const textOf = ({ state, error, isAnswered, mayDiscard }) => {
        if (state === "refused") return L("Not sent: {reason}", { reason: error });
        if (state === "sending") return L("Sending");
        if (state === "held") return L("Waiting until you sign in again");
        if (mayDiscard) return L("Waiting for the server, which may have it already");
        return isAnswered ? L("Waiting for the server") : L("Waiting for a network");
    };
    // The lines of what waits or was refused, each with what can be done about it. label: the record, where the row says it already
    const linesOf = (list, label) => {
        const button = (words, onClick, name) => h(root.Vue.resolveComponent("q-btn"), { flat: true, dense: true, noCaps: true, size: "sm", label: words, onClick, ["data-queued-" + name]: "" });
        // one that goes at once is not told
        return list.filter((one) => one.state !== "sending" || one.isSlow).map((one) => {
            const isBad = one.state === "refused", act = label && one.words.startsWith(label + ": ") ? one.words.slice(label.length + 2) : one.words;
            return h("div", { key: one.clientRef + "/" + one.part, class: "row items-center q-gutter-x-xs text-caption " + (isBad ? "text-negative" : "m-muted"), "data-queued": one.state }, [
                h(root.Vue.resolveComponent("q-icon"), { name: isBad ? "sym_o_error" : "sym_o_schedule", size: "16px", "aria-hidden": "true" }),
                h("span", (act ? act + " · " : "") + textOf(one)),
                isBad ? button(L("Retry"), () => queue.retry(one.clientRef), "retry") : null,
                one.mayDiscard ? button(L("Discard"), () => queue.discard(one.clientRef, one.part), "discard") : null,
                !isBad && one.state !== "sending" && !one.isSent ? button(L("Take back"), () => queue.take(one.clientRef), "take") : null]);
        });
    };
    /** What waits or was refused for a record, by its row */
    const Rows = {
        name: "mQueuedRows",
        props: { record: { type: String, required: true }, label: { type: String, default: "" } },
        render() { return linesOf(queue.waiting(this.record), this.label); }
    };
    /** The same of the records that have no row in the page (queue.rest) */
    const Rest = {
        name: "mQueuedRestRows",
        props: { by: { type: String, required: true } },
        // the page is drawn again once one of them arrived
        mounted() { this.unfollow = follow({ by: this.by, vm: this }); },
        beforeUnmount() { this.unfollow(); },
        render() { return linesOf(queue.rest(this.by), ""); }
    };
    queue.components = { "m-queued-rows": Rows, "m-queued-rest-rows": Rest };
})(typeof window !== "undefined" ? window : globalThis);
