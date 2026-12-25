/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

/*
 * A form filled in by several people together in the /qapps page (docs/logic/Entity-Watch.md, Editing a form together).
 *
 *   - The server says of a form which record it is about and by which key all who have it open know it (co-edit of m-form). The
 *     window that says who else has the record open (WebrootWatch.js) offers to edit it together, and says when others do.
 *   - Over the notification socket the page joins the form (join), sends what its user types (set, each answered with the
 *     version the value has: ack), which field they are in (focus) and their saves (saving, saved), and takes what the others
 *     send. One value stands in each field, the last one set; the server's order is everyone's.
 *   - A value is sent as it is the same for all (kinds): a date and time as the instant, a number without separators.
 *   - Of a longer text (a text area) what was changed in it is sent, and the changes of all are merged: the server puts each
 *     where it belongs now, and the page puts the server's text around what its user typed since (merge).
 *   - What the others typed is not the user's own: it is never kept, asked about or put back as such. A save saves all of it,
 *     as the user who saves; the others' forms then stand on what was saved, and take the changed page by themselves.
 *   - Of each field the page keeps what the value in the form was made of (known): what the others had of it when it was told
 *     last, or the page's own value. What the form shows beyond that is the user's, and only that is sent. It stays over a lost
 *     connection, over leaving and over a form made again as far as the user typed in it, so who comes back sends nothing of
 *     the others' as their own and no text a second time (joined). The terminal's together.rs says the same at length.
 *
 * Loaded after WebrootWatch.js, whose tab, checks and window it uses. Its tests are test/client/WebrootTogether.spec.js.
 */
(function (root) {
    "use strict";

    const moqui = root.moqui;
    const watch = moqui.watch;
    const reactive = (obj) => (root.Vue && root.Vue.reactive ? root.Vue.reactive(obj) : obj);
    const raw = (obj) => (root.Vue && root.Vue.markRaw ? root.Vue.markRaw(obj) : obj);

    const SECOND = 1000;
    // what is typed is sent this long after, once for keys that come together
    const TYPED = 200;
    // the server takes a page's word on what its user may edit for a little over three minutes
    const RENEW = 110 * SECOND;
    // a form made again (after a save, an applied change) is the same one to the others
    const GONE = 5 * SECOND;
    // the waits before a join is tried again
    const RETRIES = [1.5 * SECOND, 3 * SECOND, 6 * SECOND, 15 * SECOND, 30 * SECOND];
    const SAVING = 20 * SECOND;
    const own = (obj, key) => Object.prototype.hasOwnProperty.call(obj, key);
    const copy = (value) => (Array.isArray(value) ? value.slice() : value);
    const alike = (a, b) => JSON.stringify(a === undefined ? null : a) === JSON.stringify(b === undefined ? null : b);

    // The values as they are sent: out gives undefined for one that is not finished (half a date), which is not sent.
    // an empty control with a mask shows its places: ____-__-__
    const blank = (shown) => shown === "" || (shown.includes("_") && !/[\p{L}\p{N}]/u.test(shown));
    const blankOf = (mask) => mask.replace(/\w/g, "_");
    const isDate = (shown, mask) => {
        const date = root.Quasar.date;
        const at = date.extractDate(shown, mask);
        return !Number.isNaN(at.getTime()) && date.formatDate(at, mask) === shown;
    };
    const text = { out: (value) => (value === null || value === undefined ? "" : typeof value === "object" ? undefined : String(value)), into: (value) => value };
    const kinds = {
        text,
        // a number input's own value, which no locale changes
        plain: text,
        // a longer text: every page has its lines end alike, as a text area gives them
        long: { out: (value) => { const shown = text.out(value); return shown === undefined ? shown : shown.replace(/\r\n?/g, "\n"); }, into: (value) => value },
        number: {
            out(value) {
                const shown = String(value === null || value === undefined ? "" : value).trim();
                if (!shown) return "";
                const plain = shown.split(moqui.thousandSeparator).join("").replace(moqui.decimalSeparator, ".");
                return /^-?(\d+\.?\d*|\.\d+)$/.test(plain) ? plain : undefined;
            },
            into: (value) => String(value).replace(".", () => moqui.decimalSeparator)
        },
        choice: { out: (value) => (value === undefined || value === "" ? null : value !== null && typeof value === "object" ? undefined : value), into: (value) => value },
        choices: { out: (value) => (Array.isArray(value) ? value.map(String) : value === null || value === undefined || value === "" ? [] : typeof value === "object" ? undefined : [String(value)]), into: (value) => value },
        // a date and time in the format of its field (a Quasar mask), where the user is
        instant: {
            out(value, mask) {
                if (value === null || value === undefined || value === "") return null;
                const shown = String(value);
                if (blank(shown)) return null;
                return !shown.includes("_") && isDate(shown, mask) ? instantOf(root.Quasar.date.extractDate(shown, mask)) : undefined;
            },
            into(value, mask) {
                if (value === null) return blankOf(mask);
                return root.Quasar.date.formatDate(shownAt(value), mask);
            }
        },
        // a date or a time alone, the same text for all: a part of one would come back from a control with its places
        date: {
            out(value, mask) {
                const shown = text.out(value);
                if (shown === undefined || blank(shown)) return shown && "";
                return !shown.includes("_") && isDate(shown, mask) ? shown : undefined;
            },
            into: (value, mask) => value || blankOf(mask)
        },
        // another text with a mask
        masked: { out: (value) => { const shown = text.out(value); return shown === undefined || shown === "" ? shown : blank(shown) ? "" : shown.includes("_") ? undefined : shown; }, into: (value) => value }
    };
    // The parts of an instant where the user is, as a Date whose own parts (where the browser is) they are.
    const shownAt = (instant) => {
        const parts = {};
        new Intl.DateTimeFormat("en-US", { year: "numeric", month: "numeric", day: "numeric", hour: "numeric", minute: "numeric", second: "numeric", hourCycle: "h23",
            timeZone: watch.timeZone }).formatToParts(new Date(instant)).forEach((one) => { parts[one.type] = Number(one.value); });
        return new Date(parts.year, parts.month - 1, parts.day, parts.hour, parts.minute, parts.second);
    };
    const instantOf = (shown) => {
        const wanted = shown.getTime();
        // twice: the first guess may lie on the other side of a change of the clocks
        let instant = wanted;
        for (let at = 0; at < 2; at++) instant += wanted - shownAt(instant).getTime();
        return instant;
    };
    const kindOf = (kind) => {
        const at = String(kind).indexOf(" ");
        const name = at < 0 ? kind : kind.slice(0, at);
        return own(kinds, name) ? { of: kinds[name], mask: at < 0 ? "" : kind.slice(at + 1) } : null;
    };
    const later = (a, b) => {
        const [one, two] = [a, b].map((version) => String(version).split("-").map(Number));
        return one[0] !== two[0] ? one[0] > two[0] : one[1] !== two[1] ? one[1] > two[1] : (one[2] || 0) > (two[2] || 0);
    };

    // ---- longer texts, as moqui-collab form/long.rs has them ----

    const isHigh = (text, at) => { const code = text.charCodeAt(at); return code >= 0xd800 && code < 0xdc00; };
    const isLow = (text, at) => { const code = text.charCodeAt(at); return code >= 0xdc00 && code < 0xe000; };
    // What makes b of a: [from, how many out, what is put]; null when they are the same.
    const changeOf = (a, b) => {
        if (a === b) return null;
        const most = Math.min(a.length, b.length);
        let start = 0;
        while (start < most && a[start] === b[start]) start++;
        // not between the two halves of one character
        if (start && isHigh(a, start - 1)) start--;
        let end = 0;
        while (end < most - start && a[a.length - 1 - end] === b[b.length - 1 - end]) end++;
        if (end && isLow(a, a.length - end)) end--;
        return [start, a.length - end - start, b.slice(start, b.length - end)];
    };
    // The change mine in the text that theirs made of the one both were made in.
    const over = ([at, out, put], [from, gone, came]) => {
        const [to, until] = [at + out, from + gone];
        if (until <= at) return [at - gone + came.length, out, put];
        if (to <= from) return [at, out, put];
        if (at >= from) return [from + came.length, Math.max(0, to - until), put];
        if (to <= until) return [at, from - at, put];
        return [at, from - at + came.length + to - until, put + came];
    };
    const made = (text, [at, out, put]) => text.slice(0, at) + put + text.slice(at + out);
    // The same place by place, by words, the last in the text first, so each stands where it says when those before it in the
    // list were made: what stayed between two changes is of neither, so it is there once when both sides changed around it.
    // The shortest way from one to the other (Myers); null when that is very long.
    const wordsOf = (text) => text.match(/[\p{L}\p{N}\p{M}_]+|\s|[^\p{L}\p{N}\p{M}_\s]/gu) || [];
    const MOST_CHANGES = 600;
    // the places the server takes in one change
    const MOST_PLACES = 300;
    // the bytes of a message it reads (moqui-host notws/form.rs)
    const MOST_SENT = 128 * 1024;
    const tooLarge = (what) => { const text = JSON.stringify(what); return text.length * 3 > MOST_SENT && new root.TextEncoder().encode(text).length > MOST_SENT - 200; };
    const changesOf = (a, b) => {
        if (a === b) return [];
        let [from, to] = [wordsOf(a), wordsOf(b)];
        let [first, place] = [0, 0];
        while (first < from.length && first < to.length && from[first] === to[first]) place += from[first++].length;
        let last = 0;
        while (last < from.length - first && last < to.length - first && from[from.length - 1 - last] === to[to.length - 1 - last]) last++;
        [from, to] = [from.slice(first, from.length - last), to.slice(first, to.length - last)];
        const steps = shortest(from, to);
        if (!steps) return [changeOf(a, b)];
        const list = [];
        let [i, j, one] = [0, 0, null];
        steps.forEach((step) => {
            if (step === "same") { place += from[i++].length; j++; one = null; return; }
            if (!one) list.unshift(one = [place, 0, ""]);
            if (step === "out") { one[1] += from[i].length; place += from[i++].length; } else one[2] += to[j++];
        });
        // within a word that got longer or shorter, only what was put in it or taken out; of a word in another's place nothing is
        // kept, or two such by two users would mix
        return list.map((change) => {
            if (!change[1] || !change[2]) return change;
            const [at, out, put] = changeOf(a.slice(change[0], change[0] + change[1]), change[2]);
            return out && put ? change : [change[0] + at, out, put];
        });
    };
    // The words, not the spaces, that are in each of the two once are what both have, in the longest order they have in common, and
    // the shortest way is found between them. A word stays itself then, wherever a user put others around it (patience).
    const shortest = (from, to) => {
        const once = (list) => {
            const at = new Map();
            list.forEach((word, place) => { if (/\S/.test(word)) at.set(word, at.has(word) ? -1 : place); });
            return at;
        };
        const [here, there] = [once(from), once(to)];
        // of the pairs in the order of the one, the longest run that is in order in the other too
        const ends = [];
        here.forEach((at, word) => {
            const place = there.get(word);
            if (at < 0 || place === undefined || place < 0) return;
            let [low, high] = [0, ends.length];
            while (low < high) { const middle = (low + high) >> 1; if (ends[middle].place < place) low = middle + 1; else high = middle; }
            ends[low] = { at, place, before: ends[low - 1] || null };
        });
        const fixed = [];
        for (let one = ends[ends.length - 1]; one; one = one.before) fixed.unshift(one);
        let [i, j, all] = [0, 0, []];
        for (const { at, place } of fixed.concat({ at: from.length, place: to.length })) {
            const steps = ways(from.slice(i, at), to.slice(j, place));
            if (!steps) return null;
            all = all.concat(steps, at < from.length ? ["same"] : []);
            [i, j] = [at + 1, place + 1];
        }
        return all;
    };
    const ways = (from, to) => {
        const [n, m] = [from.length, to.length];
        const most = Math.min(n + m, MOST_CHANGES);
        const middle = most + 1;
        const reach = new Int32Array(2 * most + 3);
        const trace = [];
        for (let d = 0; d <= most; d++) {
            trace.push(reach.slice(middle - d - 1, middle + d + 2));
            for (let k = -d; k <= d; k += 2) {
                let x = k === -d || (k !== d && reach[middle + k - 1] < reach[middle + k + 1]) ? reach[middle + k + 1] : reach[middle + k - 1] + 1;
                while (x < n && x - k < m && from[x] === to[x - k]) x++;
                reach[middle + k] = x;
                if (x < n || x - k < m) continue;
                // back from the end, by what each step could reach before it
                const steps = [];
                let [at, was] = [x, k];
                for (let e = d; e >= 0; e--) {
                    const before = (diagonal) => trace[e][diagonal + e + 1];
                    const put = was === -e || (was !== e && before(was - 1) < before(was + 1));
                    const prior = e ? (put ? was + 1 : was - 1) : 0;
                    const start = e ? (put ? before(prior) : before(prior) + 1) : 0;
                    while (at > start) { steps.push("same"); at--; }
                    if (!e) break;
                    steps.push(put ? "put" : "out");
                    if (!put) at--;
                    was = prior;
                }
                return steps.reverse();
            }
        }
        return null;
    };
    // The user's text and another's, both made of base, as one.
    const merge = (base, mine, theirs) => {
        if (mine === base || mine === theirs) return theirs;
        if (theirs === base) return mine;
        const others = changesOf(base, theirs);
        return changesOf(base, mine).map((change) => others.reduce(over, change)).reduce(made, theirs);
    };
    // The same where nobody knows what of it the two had of each other: each has some of a draft that is gone. A word both have is
    // there once, one of base that either took out is gone, and each keeps what it alone has.
    const union = (base, mine, theirs) => {
        const [own, others] = [wordsOf(mine), wordsOf(theirs)];
        const steps = mine === base || mine === theirs ? null : shortest(own, others);
        if (!steps) return merge(base, mine, theirs);
        const words = wordsOf(base);
        const ofBase = (list) => {
            const found = [];
            let at = 0;
            (shortest(words, list) || []).forEach((step) => { if (step === "same") found[at++] = true; else if (step === "put") at++; });
            return found;
        };
        const [ownBase, othersBase] = [ofBase(own), ofBase(others)];
        let [i, j, all] = [0, 0, ""];
        steps.forEach((step) => {
            if (step === "same") { all += own[i++]; j++; }
            else if (step === "out") { if (!ownBase[i]) all += own[i]; i++; }
            else { if (!othersBase[j]) all += others[j]; j++; }
        });
        return all;
    };
    // Where a place in a text is once it was changed: before what is put there.
    const moved = (place, [at, out, put]) => (place <= at ? place : place >= at + out ? place - out + put.length : at + put.length);

    const together = {
        // the forms of the page that may be shared, by key
        shares: new Map(),
        // the records the user edits together, "entity id", for as long as the page is about them
        records: new Set(),
        no: 0,
        // by record (recordOf): can (the page has a form of it), on, peers ({mark, label}), offers (the marks of those who share it), saving
        state: reactive({ rooms: {} }),

        // ---- the forms ----

        // m-form is there: when it may be shared it is known, and joined when the user edits its record together.
        add(form) {
            const [key, entity, ...id] = String(form.coEdit || "").split(" ");
            if (!watch || !watch.on || !entity || form.disable) return;
            let share = together.shares.get(key);
            if (!share) {
                // known: what the form's values were made of, in the draft named so; first: what a field had before another's first
                // value; mine: the longer texts with words of the user's; whole: those whose next change goes with the text it is made
                // in; told: those the user knows to be too long; owed: what a save of the user's own had whose last change was on its
                // way; saves: what the last save had of each field, and the version it was made of; anew: the form was made again since
                // it was in the room
                share = raw({ key, entity, id: id.join(" "), at: { entity, id: id.join(" ") }, form: null, joined: false, draft: "", fields: {}, known: {}, versions: {}, flying: {}, first: {}, dirty: new Set(), mine: new Set(),
                    later: {}, held: null, put: {}, whole: {}, told: new Set(), refused: {}, owed: {}, saves: {}, anew: false, hurry: false, peers: [], offers: [], saving: "", tries: 0, savedAt: 0, focus: "" });
                together.shares.set(key, share);
            }
            clearTimeout(share.goneTimer);
            share.form = raw({ vm: form });
            Object.assign(share, { put: {}, later: {}, held: null, joined: false, anew: true, first: {} });
            share.dirty.clear();
            // what the form shows was read now, but for what the user typed in the one before: that is made of what it was made of
            const carried = form.watchCarried_ || {};
            [share.known, share.flying, share.versions].forEach((of) => Object.keys(of).forEach((name) => { if (!own(carried, name)) delete of[name]; }));
            const el = form.$el;
            if (el && el.addEventListener) {
                el.addEventListener("focusin", (event) => together.focused(share, form, event.target));
                el.addEventListener("focusout", () => together.focused(share, form, null));
                // a character being composed is not taken apart: what comes for the text waits
                el.addEventListener("compositionstart", () => { if (share.form && share.form.vm === form) share.held = share.held || []; });
                el.addEventListener("compositionend", () => setTimeout(() => {
                    const held = share.held || [];
                    share.held = null;
                    held.forEach(together.hear);
                }, 0));
            }
            if (together.wanted(share)) together.join(share);
            // the page may say which record it is about after its forms are there
            else setTimeout(() => { if (!share.joined && together.wanted(share)) together.join(share); together.draw(); }, 0);
            together.draw();
        },
        // The record a form is edited together with: its own when the page is about it, or names none, else the one the page is
        // about (the form of an order's line, on the order's page).
        recordOf(share) {
            if (share.form) {
                const about = ((moqui.webrootVue && moqui.webrootVue.screenContexts) || []).map((one) => one.value).filter((one) => one && one.recordEntity && one.recordId)
                    .map((one) => ({ entity: one.recordEntity, id: String(one.recordId) }));
                share.at = about.find((one) => one.entity === share.entity && one.id === share.id) || about[about.length - 1] || { entity: share.entity, id: share.id };
            }
            return share.at.entity + " " + share.at.id;
        },
        wanted: (share) => together.records.has(together.recordOf(share)),
        remove(form) {
            const share = together.of(form);
            if (!share) return;
            // what was typed a moment ago goes before the form does
            if (share.joined) together.flush(share);
            share.form = null;
            share.goneTimer = setTimeout(() => {
                together.leave(share);
                together.shares.delete(share.key);
                const record = together.recordOf(share);
                if (!Array.from(together.shares.values()).some((one) => together.recordOf(one) === record)) together.records.delete(record);
                together.draw();
            }, GONE);
            together.draw();
        },
        of(form) {
            for (const share of together.shares.values()) if (share.form && share.form.vm === form) return share;
            return null;
        },
        // The page has its socket (watch.start).
        start() {
            if (together.started || !watch.client) return;
            together.started = true;
            watch.client.registerListener("ALL", together.hear);
            watch.client.onState((state) => {
                if (state === "open") together.shares.forEach((share) => { share.joined = false; if (together.wanted(share)) together.join(share, 300); });
            });
        },

        // The user turned it off.
        stop() {
            together.records.clear();
            together.shares.forEach((share) => { together.leave(share); clearTimeout(share.goneTimer); });
            together.shares.clear();
            together.draw();
        },

        // ---- the socket ----

        send(share, kind, more) {
            const client = watch.client;
            if (!client || !client.isOpen()) return false;
            // the server knows a frame by its first name
            client.send(Object.assign({ form: kind, tab: watch.tab, key: share.key }, more));
            return true;
        },
        // The user edits the record together from now on, and no more.
        begin(record) {
            together.records.add(record);
            together.shares.forEach((share) => { if (share.form && together.recordOf(share) === record) { share.tries = 0; together.join(share); } });
            together.draw();
        },
        end(record) {
            together.records.delete(record);
            together.shares.forEach((share) => { if (together.recordOf(share) === record) together.leave(share); });
            together.draw();
        },
        join(share, wait) {
            clearTimeout(share.joinTimer);
            const go = () => {
                if (!share.form || share.joined || !together.wanted(share)) return;
                // a page out of view asks when it is looked at again
                if (!watch.visible()) { share.joinTimer = setTimeout(go, 5 * SECOND); return; }
                const part = watch.partOf(share.form.vm);
                if (part && watch.now() - part.at > RENEW) watch.look(part);
                together.send(share, "join", { kinds: Object.keys(kinds) });
            };
            if (wait) share.joinTimer = setTimeout(go, wait); else go();
        },
        again(share) {
            const wait = RETRIES[Math.min(share.tries, RETRIES.length - 1)];
            share.tries++;
            together.join(share, wait);
        },
        leave(share) {
            clearTimeout(share.joinTimer);
            clearTimeout(share.sendTimer);
            if (share.joined) { together.flush(share); together.send(share, "leave"); }
            // what the others typed stays in the form, as the user's own from now on
            if (share.form) Object.keys(share.put).forEach((name) => { if (share.form.vm.watchAuto_) delete share.form.vm.watchAuto_[name]; });
            Object.assign(share, { joined: false, peers: [], saving: "", later: {}, held: null, put: {} });
            share.dirty.clear();
            together.mark(share);
        },
        hear(message) {
            if (!watch.on || !message || typeof message.form !== "string" || message.tab !== watch.tab) return;
            const share = together.shares.get(message.key);
            if (!share) return;
            const { form } = message;
            if (share.held && share.joined && message.field && together.long(share, message.field)) { share.held.push(message); return; }
            if (form === "joined") together.joined(share, message);
            else if (form === "open") share.offers = message.peers || [];
            else if (form === "left") {
                share.joined = false;
                share.peers = [];
                if (["unknown", "lapsed", "gone"].includes(message.why)) { if (together.wanted(share)) together.again(share); }
                else together.end(together.recordOf(share));
            } else if (!share.joined) return;
            else if (form === "set") together.take(share, message.field, message.value, message.version);
            else if (form === "ack") together.acked(share, message);
            else if (form === "peers") share.peers = message.peers || [];
            else if (form === "saving") {
                share.saving = message.by;
                clearTimeout(share.savingTimer);
                share.savingTimer = setTimeout(() => { share.saving = ""; together.draw(); }, SAVING);
            } else if (form === "saved") together.savedBy(share, message);
            else if (form === "busy" && message.field) setTimeout(() => together.typed(share, message.field), 5 * SECOND);
            together.mark(share);
            together.draw();
        },

        // ---- values ----

        // The value of a field as it is sent; undefined for one that is not finished, or not shared.
        value(share, name) {
            const kind = kindOf(share.fields[name]);
            return kind && share.form ? kind.of.out(share.form.vm.fields[name], kind.mask) : undefined;
        },
        long: (share, name) => share.fields[name] === "long",
        // What a field came with; a text a control put in (a default) is not the user's: each who has the form open got it.
        began(share, name) {
            const form = share.form.vm;
            const kind = kindOf(share.fields[name]);
            const value = kind ? kind.of.out(own(share.first, name) ? share.first[name] : together.shownFirst(form, name), kind.mask) : undefined;
            return value === undefined ? null : value;
        },
        shownFirst: (form, name) => (own(form.watchAuto_ || {}, name) ? form.watchAuto_[name] : form.fieldsOriginal[name]),
        // The draft is here (values, not saved yet): what the others typed goes in, what the user typed since they were told last
        // goes out, and a short field that has both is asked about. A field the draft has nothing of was saved (kept: with what), or
        // the draft is a new one, as nobody was in the room for a while.
        joined(share, message) {
            if (!share.form) return;
            // the user stopped before the answer: the server has them in the room
            if (!together.wanted(share)) { together.send(share, "leave"); return; }
            // the answer to a join asked twice, or the server says all anew as some of it did not go through
            if (share.joined && message.draft && share.draft === message.draft) { together.toldAgain(share, message); return; }
            const form = share.form.vm;
            const { known: before, flying: flew, owed, saves, anew } = share;
            // what was heard of a draft that is gone says nothing of what this one has
            const gone = !!share.draft && !!message.draft && share.draft !== message.draft;
            // a field written in a way this page does not know is left alone
            const fields = Object.fromEntries(Object.entries(message.fields || {}).filter(([, kind]) => kindOf(kind)));
            Object.assign(share, { joined: true, tries: 0, draft: message.draft || "", fields, versions: {}, flying: {}, later: {}, held: null, known: {}, whole: {}, refused: {}, owed: {}, anew: false, peers: message.peers || [], offers: [], saving: message.saving || "" });
            share.dirty.clear();
            const typed = new Set(watch.typedNames(form));
            const values = message.values || {};
            const isSaved = (name) => (message.saved || []).includes(name);
            const [told, saved] = [{}, {}];
            Object.keys(share.fields).forEach((name) => {
                const long = together.long(share, name);
                const mine = together.value(share, name);
                const users = typed.has(name) || (long && !anew && share.mine.has(name));
                const [value, version] = own(values, name) ? values[name] : [undefined, null];
                // of a form made again only what the user typed goes on
                const knew = (own(flew, name) || own(before, name)) && (!anew || users);
                const heard = knew && !gone;
                const began = together.began(share, name);
                // a change on its way when the connection was lost is in the draft, or not
                const arrived = own(flew, name) && (message.arrived !== undefined ? (message.arrived || {})[name] >= flew[name].no
                    : long ? message.had >= flew[name].no : version && alike(value, flew[name].value));
                const base = !heard ? began : own(flew, name) ? (arrived ? flew[name].value : flew[name].base) : before[name];
                const changed = mine === undefined ? users : (users || heard) && !alike(mine, base);
                const due = (from) => { share.known[name] = from; together.typed(share, name); };
                // both typed another value in a short field: theirs is shown, and the user is asked
                const takes = (theirs, at) => {
                    share.versions[name] = { version: at, value: theirs };
                    share.known[name] = theirs;
                    if (alike(mine, theirs)) return;
                    if (changed && alike(base, theirs)) { together.typed(share, name); return; }
                    const kept = changed ? { value: copy(form.fields[name]), text: watch.textOf(form, name) } : null;
                    together.put(share, name, theirs);
                    if (kept) watch.conflict(form, name, kept);
                };
                if (!version) {
                    const kept = heard && own(message.kept || {}, name) ? message.kept[name] : null;
                    // what was typed since goes in what the others saved meanwhile
                    if (kept && changed && long) together.now(share, name, base, kept[0], kept[1]);
                    else if (kept && changed) takes(kept[0], kept[1]);
                    else if (kept) { takes(kept[0], kept[1]); saved[name] = form.fields[name]; }
                    // of a draft that is gone a longer text goes on with all that it had
                    else if (!isSaved(name) && message.saved && (users || (gone && knew && long && !alike(mine, began)))) due(began);
                    // not what a save of the user's own had, whose change did not arrive
                    else if (changed && (users || !own(owed, name))) due(base);
                    else {
                        share.known[name] = mine === undefined ? null : mine;
                        if (heard && isSaved(name)) saved[name] = form.fields[name];
                    }
                    return;
                }
                // a save of the user's own had it, which the draft is told, and what was saved
                const had = own(saves, name) && !later(version, saves[name]);
                if (had || (own(owed, name) && (alike(value, owed[name].value) || (owed[name].flying !== undefined && alike(value, owed[name].flying))))) {
                    share.versions[name] = { version, value };
                    share.known[name] = value;
                    told[name] = version;
                    if (mine === undefined || alike(mine, value)) return;
                    if (!users) share.owed[name] = { value: mine };
                    together.typed(share, name);
                    return;
                }
                if (long) together.now(share, name, base, value, version, gone && knew ? union : merge);
                else takes(value, version);
            });
            if (Object.keys(told).length) together.send(share, "saved", { ok: true, fields: told });
            // what others saved while the page was away it stands on, and takes as if it was now
            if (Object.keys(saved).length) together.stands(share, saved);
        },
        // The draft once more, while the page is in the room: what it did not hear of. A change that is on its way still comes to the
        // server after this was said.
        toldAgain(share, message) {
            share.peers = message.peers || [];
            const kept = message.kept || {};
            Object.entries(Object.assign({}, message.values, kept)).forEach(([name, [value, version]]) => {
                const flying = share.flying[name];
                // one written in another way by now is left alone
                if (!own(share.fields, name) || !kindOf((message.fields || {})[name])) return;
                if (flying && (message.arrived || {})[name] >= flying.no) {
                    delete share.flying[name];
                    delete share.later[name];
                    if (together.long(share, name)) together.now(share, name, flying.value, value, version);
                    else {
                        share.known[name] = value;
                        share.versions[name] = { version, value };
                        if (!alike(value, flying.value) && !share.dirty.has(name)) together.put(share, name, value);
                    }
                    together.settle(share, name);
                } else if (!share.versions[name] || later(version, share.versions[name].version)) together.take(share, name, value, version);
            });
            together.standOn(share, Object.fromEntries(Object.entries(kept).map(([name, at]) => [name, at[1]])));
        },
        // The form stands on these values from now on: they are saved.
        stands(share, saved) {
            watch.saved(share.form.vm, saved);
            Object.keys(saved).forEach((name) => { share.first[name] = copy(saved[name]); });
            share.savedAt = watch.now();
        },
        take(share, name, value, version) {
            if (!own(share.fields, name) || !share.form) return;
            if (together.long(share, name)) {
                // the answer to the change on its way comes first: it says where that went
                if (share.flying[name]) share.later[name] = { version, value };
                else together.now(share, name, share.known[name], value, version);
                return;
            }
            // the user's own value is on its way: it is the later one
            if (share.flying[name] || share.dirty.has(name)) return;
            share.versions[name] = { version, value };
            share.known[name] = value;
            const refused = own(share.refused, name);
            delete share.refused[name];
            if (alike(together.value(share, name), value)) return;
            const form = share.form.vm;
            const kept = refused ? { value: copy(form.fields[name]), text: watch.textOf(form, name) } : null;
            together.put(share, name, value);
            if (kept) watch.conflict(form, name, kept);
        },
        // The text of all is this now, of which the user's is made of base: theirs goes in around what the user typed since.
        now(share, name, base, value, version, how) {
            const mine = together.value(share, name);
            const all = (how || merge)(base, mine, value);
            if (mine !== base) share.mine.add(name);
            share.known[name] = value;
            share.versions[name] = { version, value };
            if (all !== mine) together.put(share, name, all);
            if (all !== value) together.typed(share, name);
        },
        // Put another's value in the form. It is not what the user typed (watch.typedNames).
        put(share, name, value) {
            const form = share.form.vm;
            const kind = kindOf(share.fields[name]);
            const shown = kind.of.into(value, kind.mask);
            const control = together.long(share, name) ? watch.control(form, name) : null;
            if (control && control === root.document.activeElement && typeof control.selectionStart === "number") together.keepPlace(control, shown);
            share.put[name] = shown;
            if (!own(share.first, name)) share.first[name] = copy(together.shownFirst(form, name));
            form.watchAuto_ = Object.assign({}, form.watchAuto_, { [name]: copy(shown) });
            form.fields[name] = copy(shown);
        },
        // The text a user is in is about to be another: they stay where they are in it.
        keepPlace(control, shown) {
            const changes = changesOf(control.value, shown);
            if (!changes.length) return;
            const place = [control.selectionStart, control.selectionEnd].map((at) => changes.reduce(moved, at));
            const { selectionDirection, scrollTop } = control;
            let left = 10;
            const go = () => {
                if (control.value !== shown) { if (--left > 0) Promise.resolve().then(go); return; }
                control.setSelectionRange(place[0], place[1], selectionDirection);
                control.scrollTop = scrollTop;
            };
            Promise.resolve().then(go);
        },
        // Whether the value of a field of a form's fields is one that another put there: a control that depends on it leaves its
        // own value alone, as theirs comes too.
        others(fields, name) {
            for (const share of together.shares.values())
                if (share.joined && share.form && share.form.vm.fields === fields) return own(share.put, name) && alike(share.put[name], fields[name]);
            return false;
        },
        // m-form: its fields changed.
        changed(form) {
            const share = together.of(form);
            if (!share || !share.joined) return;
            Object.keys(share.fields).forEach((name) => {
                if (own(share.put, name) && !alike(share.put[name], form.fields[name])) delete share.put[name];
                const value = together.value(share, name);
                if (value === undefined || alike(value, share.known[name]) || (own(share.refused, name) && alike(value, share.refused[name]))) return;
                if (together.long(share, name)) share.mine.add(name);
                together.typed(share, name);
            });
        },
        typed(share, name) {
            share.dirty.add(name);
            // a very long text goes to the others whole, so less often
            const wait = share.hurry ? 0 : together.long(share, name) ? TYPED + String(share.known[name] || "").length / 32 : TYPED;
            if (share.hurry) { clearTimeout(share.sendTimer); share.sendTimer = null; }
            if (!share.sendTimer) share.sendTimer = setTimeout(() => together.flush(share), wait);
        },
        flush(share) {
            clearTimeout(share.sendTimer);
            share.sendTimer = null;
            const names = Array.from(share.dirty);
            share.dirty.clear();
            if (!share.joined || !share.form) return;
            names.forEach((name) => {
                const value = together.value(share, name);
                if (value === undefined || alike(value, share.known[name])) return;
                const before = share.known[name];
                let what = { value };
                if (together.long(share, name)) {
                    // the next change when this one's place is known (acked)
                    if (share.flying[name]) return;
                    const at = share.versions[name];
                    const places = changesOf(before, value);
                    what = Object.assign({ edit: places.length > MOST_PLACES ? [changeOf(before, value)] : places }, at && !share.whole[name] ? { base: at.version } : { from: before });
                }
                const no = ++together.no;
                const unanswered = share.flying[name];
                share.known[name] = value;
                delete share.refused[name];
                // of changes that were not answered nobody knows which arrived: the base is that of the first
                share.flying[name] = { no, value, base: unanswered ? unanswered.base : before };
                if (tooLarge(what)) { together.acked(share, { form: "ack", field: name, no }); return; }
                // no socket now: it is told apart from the draft when the page is back in the room
                if (!together.send(share, "set", Object.assign({ field: name, no }, what))) {
                    share.known[name] = before;
                    if (unanswered) share.flying[name] = unanswered; else delete share.flying[name];
                }
            });
        },
        acked(share, message) {
            const flying = share.flying[message.field];
            if (!flying || flying.no !== message.no) return;
            const name = message.field;
            delete share.flying[name];
            const next = share.later[name];
            delete share.later[name];
            if (!message.version) {
                share.known[name] = flying.base;
                if (together.long(share, name) && share.versions[name] && !share.whole[name]) {
                    // the server does not know the text by its version any more: once again with the text itself
                    share.whole[name] = true;
                    if (share.form) together.typed(share, name);
                } else {
                    // it is too long, and stays here, which the user is told once
                    delete share.whole[name];
                    share.refused[name] = flying.value;
                    const known = share.told.has(name);
                    share.told.add(name);
                    if (share.form && !known) moqui.notifyMessages(null, [moqui.t("{field} is too long to edit together: the others do not see what you typed in it").replace("{field}", () => watch.labelOf(share.form.vm, name))]);
                }
            } else if (together.long(share, name)) {
                const value = own(message, "value") ? message.value : flying.value;
                // refused with the text there is: the change is made again in that
                if (share.form) together.now(share, name, message.refused ? flying.base : flying.value, value, message.version);
                else share.versions[name] = { version: message.version, value };
            } else share.versions[name] = { version: message.version, value: flying.value };
            if (message.version) { delete share.whole[name]; if (!message.refused) share.told.delete(name); }
            if (next && share.form && (!share.versions[name] || later(next.version, share.versions[name].version))) together.now(share, name, share.known[name], next.value, next.version);
            together.settle(share, name);
        },
        // The server has the last change of a field, which was on its way when the user saved it: it is told that this is saved.
        settle(share, name) {
            const at = share.versions[name];
            if (!own(share.owed, name) || !at || !alike(at.value, share.owed[name].value)) return;
            delete share.owed[name];
            together.send(share, "saved", { ok: true, fields: { [name]: at.version } });
        },

        // ---- saves ----

        // Someone else is saving the form: it is not sent now.
        held(form) {
            const share = together.of(form);
            return !!share && share.joined && !!share.saving;
        },
        // The form is sent. The answer takes whether it was saved. Out of the room, or without a connection, it is told to the others
        // once the page is with them again (joined).
        saving(form) {
            const share = together.of(form);
            if (!share) return null;
            if (share.joined) together.flush(share);
            const [shown, was] = [{}, {}];
            Object.keys(form.fields).forEach((name) => { shown[name] = copy(form.fields[name]); });
            Object.keys(share.fields).forEach((name) => {
                const [flying, at] = [share.flying[name], share.versions[name]];
                was[name] = { flying: flying && flying.value, version: at && at.version, ahead: !!flying || !alike(share.known[name], together.value(share, name)) };
            });
            // the rest of a text whose change is on its way goes as soon as that is answered
            if (share.joined) { together.send(share, "saving"); share.hurry = true; }
            return (ok) => {
                share.hurry = false;
                const fields = {};
                // the page may have come into the room meanwhile, and know only now which fields are shared
                if (ok) Object.keys(share.fields).forEach((name) => {
                    const kind = kindOf(share.fields[name]);
                    const value = own(shown, name) ? kind.of.out(shown[name], kind.mask) : undefined;
                    if (value === undefined) return;
                    const [at, one] = [share.versions[name], Object.assign({ value, ahead: true }, was[name])];
                    share.first[name] = copy(shown[name]);
                    // the value is made of the draft's at that version, whatever it is; one set by another since is not saved
                    const is = !!at && alike(at.value, one.value);
                    const version = is ? at.version : one.version;
                    if (version) { share.saves[name] = version; fields[name] = version; }
                    if (is) share.mine.delete(name);
                    else if (one.ahead) share.owed[name] = { value: one.value, flying: one.flying };
                });
                if (ok && share.joined) share.savedAt = watch.now();
                if (share.joined) together.send(share, "saved", { ok: !!ok, fields });
            };
        },
        // Whether a form made anew just after a save of those who edit it together takes what the user typed since as it is: what
        // others typed or saved beside it comes from the room.
        settled(form, name) {
            const share = together.shares.get(String(form.coEdit || "").split(" ")[0]);
            return !!share && share.joined && watch.now() - share.savedAt < 20 * SECOND && (own(share.known, name) || own(share.flying, name));
        },
        // Another's save is over: what it saved is what the form stands on, and the page it changed is taken by itself.
        savedBy(share, message) {
            share.saving = "";
            clearTimeout(share.savingTimer);
            if (!message.ok || !share.form) return;
            together.standOn(share, message.fields || {});
            share.savedAt = watch.now();
        },
        // These fields were saved, each as it was at a version.
        standOn(share, fields) {
            const saved = {};
            Object.keys(fields).forEach((name) => {
                const [at, value] = [share.versions[name], together.value(share, name)];
                // half a date is not what was saved
                if (!at || later(at.version, fields[name]) || value === undefined || !alike(value, at.value)) return;
                saved[name] = share.form.vm.fields[name];
                share.mine.delete(name);
            });
            if (Object.keys(saved).length) together.stands(share, saved);
        },
        // Whether a changed part of the page is what a save of the form in it made of it.
        takes(part) {
            const now = watch.now();
            return Array.from(together.shares.values()).some((share) => share.joined && share.form && now - share.savedAt < 20 * SECOND && watch.within(share.form.vm, watch.ownerOf(part)));
        },
        // The parts with a form that is shared, which are read again so the server knows the user still may.
        due(now) {
            const parts = new Set();
            together.shares.forEach((share) => {
                const part = share.joined && share.form ? watch.partOf(share.form.vm) : null;
                if (part && now - part.at > RENEW) parts.add(part);
            });
            return parts;
        },

        // ---- who is where ----

        focused(share, form, target) {
            if (!share.form || share.form.vm !== form) return;
            const name = target ? Object.keys(share.fields).find((one) => { const box = together.boxOf(form, one); return !!box && box.contains(target); }) || "" : "";
            clearTimeout(share.focusTimer);
            // from one field to the next is one step
            share.focusTimer = setTimeout(() => {
                if (!share.joined || share.focus === name) return;
                share.focus = name;
                together.send(share, "focus", { field: name });
            }, name ? 50 : 250);
        },
        boxOf(form, name) {
            const control = watch.control(form, name);
            return control ? control.closest(".q-field, .q-checkbox, .q-toggle, .q-option-group, .m-check, .m-radio") || control.parentElement : null;
        },
        // The name of someone in the room, when this user may see it.
        nameOf(mark) {
            for (const record of watch.state.people) {
                const person = record.people.find((one) => one.mark === mark);
                if (person) return watch.personName(person);
            }
            return moqui.t("Someone");
        },
        // The fields others are in show their names.
        mark(share) {
            const form = share.form && share.form.vm;
            if (!form || !form.$el || !form.$el.querySelectorAll) return;
            const at = new Map();
            share.peers.forEach(([mark, field]) => {
                const box = field ? together.boxOf(form, field) : null;
                if (box) at.set(box, (at.get(box) || []).concat(together.nameOf(mark)));
            });
            form.$el.querySelectorAll("[data-with]").forEach((box) => { if (!at.has(box)) box.removeAttribute("data-with"); });
            at.forEach((names, box) => { const text = names.join(", "); if (box.getAttribute("data-with") !== text) box.setAttribute("data-with", text); });
        },
        // What the window says of each record.
        draw() {
            const rooms = {};
            together.shares.forEach((share) => {
                const record = together.recordOf(share);
                const room = rooms[record] = rooms[record] || { entity: share.at.entity, id: share.at.id, can: false, on: together.records.has(record), joined: false, peers: [], offers: [], saving: "" };
                room.can = room.can || !!share.form;
                room.joined = room.joined || share.joined;
                room.saving = room.saving || share.saving;
                share.peers.forEach(([mark, field]) => {
                    const known = room.peers.find((one) => one.mark === mark);
                    const label = field && share.form ? watch.labelOf(share.form.vm, field) : "";
                    if (!known) room.peers.push({ mark, label }); else known.label = known.label || label;
                });
                if (!room.on) share.offers.forEach((mark) => { if (!room.offers.includes(mark)) room.offers.push(mark); });
            });
            const before = together.state.rooms;
            if (alike(before, rooms)) return;
            together.state.rooms = rooms;
            const came = (is) => Object.keys(rooms).some((record) => is(rooms[record]) && !(before[record] && is(before[record])));
            // others share a form of the page; or a dialog opened with a form that may be, and lies over the window that says so
            if (came((room) => room.offers.length > 0) || (watch.state.peopleOpen && watch.anyDialog() && came((room) => room.can))) watch.offered();
            watch.drawPeople();
        }
    };
    together.merge = merge;
    moqui.together = together;
})(globalThis);
