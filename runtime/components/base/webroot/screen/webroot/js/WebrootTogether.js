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
 *   - What the record has is told to the room (record), which puts in a longer text what somebody saved who is not in it, once for
 *     all; the user's own save says which values it went over (saved, of). The server believes a page that was read since the
 *     record was changed last, by the load of the part of the page the form is in.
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
        for (let step = 0; step < steps.length; step++) {
            if (steps[step] === "same") {
                let until = step;
                while (steps[until + 1] === "same") until++;
                // words in the place of others are one change, of which a space is not what stayed
                const between = one && until + 1 < steps.length && !from.slice(i, i + until + 1 - step).join("").trim();
                for (; step <= until; step++) {
                    if (between) { one[1] += from[i].length; one[2] += from[i]; }
                    place += from[i++].length;
                    j++;
                }
                step--;
                if (!between) one = null;
                continue;
            }
            if (!one) list.unshift(one = [place, 0, ""]);
            if (steps[step] === "out") { one[1] += from[i].length; place += from[i++].length; } else one[2] += to[j++];
        }
        // within a word that got longer or shorter, only what was put in it or taken out; of a word in another's place nothing is
        // kept, nor of one in the place of two, or two such by two users would mix
        return list.map((change) => {
            if (!change[1] || !change[2]) return change;
            const old = a.slice(change[0], change[0] + change[1]);
            const [at, out, put] = changeOf(old, change[2]);
            return (out && put) || isMixed(put || old.slice(at, at + out)) ? change : [change[0] + at, out, put];
        });
    };
    // Whether a part of a text has some of a word and something else.
    const isMixed = (part) => /[\p{L}\p{N}\p{M}_]/u.test(part) && /[^\p{L}\p{N}\p{M}_]/u.test(part);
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
    const inWord = (text, at) => at >= 0 && at < text.length && /[\p{L}\p{N}_]/u.test(text[at]);
    // The words and other characters of a text, each with the space after it. The first may be the space that a text begins with.
    const piecesOf = (text) => {
        const list = [];
        wordsOf(text).forEach((word) => {
            if (word.trim()) list.push({ text: word, space: "" });
            else if (list.length) list[list.length - 1].space += word;
            else list.push({ text: "", space: word });
        });
        return list;
    };
    // By piece of mine, which of theirs it is, in the order both have; -1 for one they do not have.
    const sameAs = (mine, theirs) => {
        const same = mine.map(() => -1);
        let [i, j] = [0, 0];
        (shortest(theirs.map((one) => one.text), mine.map((one) => one.text)) || []).forEach((step) => {
            if (step === "same") same[i++] = j++; else if (step === "out") j++; else i++;
        });
        return same;
    };
    // What two made of one piece of a text as one (moqui-lib text_edit.rs union and weave): what either took out is gone, and what
    // either put is there. When a good part of what they put at one place is the same it is one text, of which each has some, and is
    // there once; other words come one's after the other's.
    const union = (from, theirs, mine) => {
        [from, theirs, mine] = [from, theirs, mine].map(piecesOf);
        const [oldTheirs, oldMine] = [sameAs(theirs, from), sameAs(mine, from)];
        let all = "";
        const put = (text, space) => {
            // the words of two people are not to become one
            if (inWord(all, all.length - 1) && inWord(text, 0)) all += " ";
            all += text;
            if (text || !/\s$/.test(all)) all += space;
        };
        const weave = (theirNew, myNew) => {
            const size = (list) => list.reduce((sum, one) => sum + one.text.length, 0);
            let same = sameAs(myNew, theirNew);
            if (size(myNew.filter((_, at) => same[at] >= 0)) * 3 < Math.min(size(myNew), size(theirNew))) same = same.map(() => -1);
            let next = 0;
            myNew.forEach((one, at) => {
                const found = same.slice(at).find((other) => other >= 0);
                const until = found === undefined ? theirNew.length : found;
                theirNew.slice(next, until).forEach((other) => put(other.text, other.space));
                next = Math.max(next, until + (same[at] >= 0 ? 1 : 0));
                put(one.text, one.space);
            });
            theirNew.slice(next).forEach((other) => put(other.text, other.space));
        };
        let [next, theirNew, myNew] = [0, [], []];
        const until = (end) => { for (; next < end; next++) if (oldTheirs[next] < 0) theirNew.push(theirs[next]); };
        mine.forEach((one, at) => {
            if (oldMine[at] < 0) { myNew.push(one); return; }
            const same = oldTheirs.indexOf(oldMine[at]);
            if (same < 0) return;
            until(same);
            next = same + 1;
            weave(theirNew, myNew);
            [theirNew, myNew] = [[], []];
            put(one.text, theirs[same].space === from[oldMine[at]].space ? one.space : theirs[same].space);
        });
        until(theirs.length);
        weave(theirNew, myNew);
        return all;
    };
    // The user's text and another's, both made of base, as one. Words that both put at one place are there once: the two may know of
    // each other what nobody told.
    const merge = (base, mine, theirs) => {
        if (mine === base || mine === theirs) return theirs;
        if (theirs === base) return mine;
        const [own, others] = [changesOf(base, mine), changesOf(base, theirs)];
        let all = theirs;
        // the places from the last, each with all that the two changed there: nothing but a space stayed between
        while (own.length) {
            const [here, there] = [[], []];
            let [start, end] = [-1, 0];
            for (;;) {
                const last = (list) => (list.length ? list[0][0] + list[0][1] : -1);
                const mineNext = last(own) >= last(others);
                const list = mineNext ? own : others;
                if (!list.length || (start >= 0 && base.slice(last(list), start).trim())) break;
                const change = list.shift();
                end = Math.max(end, change[0] + change[1]);
                start = start < 0 ? change[0] : Math.min(start, change[0]);
                (mineNext ? here : there).push(change);
            }
            if (!here.length) continue;
            const old = base.slice(start, end);
            const [their, my] = [there, here].map((changes) => changes.reduce((text, [at, out, put]) => made(text, [at - start, out, put]), old));
            // what they changed before moved it
            const at = others.reduce((place, [, out, put]) => place + put.length - out, start);
            let put = my;
            if (there.length) {
                // whether a word goes on from what is before it into a text put here, or from that into what is next
                const next = at + their.length;
                const begins = (text) => inWord(all, at - 1) && (text ? inWord(text, 0) : inWord(all, next));
                const ends = (text) => (text ? inWord(text, text.length - 1) : inWord(all, at - 1)) && inWord(all, next);
                const [isBegun, isEnded] = [begins(their) || begins(my), ends(their) || ends(my)];
                // what both put in one word stays in that
                put = !old && isBegun && !/\s/.test(their + my) && their !== my ? their + my : union(old, their, my);
                if (begins(put) && !isBegun) put = " " + put;
                if (ends(put) && !isEnded) put += " ";
            }
            all = made(all, [at, their.length, put]);
        }
        return all;
    };
    // Whether a longer text of the draft lacks something of record, which the record has: saved since the draft was made, or taken
    // out by the others. The room knows which. The form does not show that text before the room answered, or a save pressed then
    // would take out of the record what was saved.
    const lacks = (value, record) => changesOf(record, value).some((change) => change[1] > 0);
    // Where a place in a text is once it was changed: before what is put there.
    const moved = (place, [at, out, put]) => (place <= at ? place : place >= at + out ? place - out + put.length : at + put.length);

    const together = {
        // what is typed is sent this long after, once for keys that come together (tests set it)
        TYPED: 200,
        // the forms of the page that may be shared, by key
        shares: new Map(),
        // the records the user edits together, "entity id", for as long as the page is about them
        records: new Set(),
        no: 0,
        joins: 0,
        // by record (recordOf): can (the page has a form of it), on, peers ({mark, label}), offers (the marks of those who share it), saving
        state: reactive({ rooms: {} }),

        // ---- the forms ----

        // m-form is there: when it may be shared it is known, and joined when the user edits its record together.
        add(form) {
            const [key, entity, ...id] = String(form.coEdit || "").split(" ");
            if (!watch || !watch.on || !entity || form.disable) return;
            let share = together.shares.get(key);
            if (!share) {
                // known: what the form's values were made of, in the draft named so
                // first: what a field had before another's first value
                // whole: the texts whose next change goes with the text it is made in
                // told: those the user knows to be too long
                // owed: what a save of the user's own had whose last change was on its way
                // saves: the version of each field the last save had
                // safe: the version that is saved, by the server's word
                // seen: the latest the user has seen, when it is none of these
                // record: what the record had when it was read last
                // tell: the fields of which the room is to know that ("own": as what the user's change is made in)
                // posted: what the user saved, when it is not known whether that is later than what others saved
                // over: what a save had while the user was not in the room, and what the form had come with
                // from: what the record had when the user's text was made of it, until one came from the room with what it has since,
                //   for a draft that is gone
                // chosen: the user chose the value when asked
                // stays: what a user who left saved, and what they made of it since goes on from what they left
                // sent: a save on its way (came: what the form came with; seen: the versions with those values, by what the room said since)
                // waits: the others were told of one
                // asked: the number of the join that was sent last
                // load: the load of its part that the form was made with
                // anew: it was made again since it was in the room
                // past: the form that was made while a save was on its way, of a page that may be from before that (isPast), and what was saved
                share = raw({ key, entity, id: id.join(" "), at: { entity, id: id.join(" ") }, form: null, joined: false, draft: "", fields: {}, known: {}, versions: {}, flying: {}, first: {}, dirty: new Set(),
                    later: {}, held: null, put: {}, whole: {}, told: new Set(), refused: {}, owed: {}, saves: {}, safe: {}, seen: {}, record: {}, tell: new Map(), posted: {}, chosen: new Set(), stays: new Set(),
                    over: {}, from: {}, sent: null, waits: false, asked: 0, load: 0, anew: false, past: null, hurry: false, peers: [], offers: [], saving: "", tries: 0, savedAt: 0, focus: "" });
                together.shares.set(key, share);
            }
            clearTimeout(share.goneTimer);
            share.form = raw({ vm: form });
            together.madeAnew(share);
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
        // The form shows what was read now, but for what the user typed in the one before: that is made of what it was made of.
        madeAnew(share) {
            const form = share.form.vm;
            const part = watch.partOf(form);
            const wasIn = share.joined;
            Object.assign(share, { load: part ? part.load : 0, put: {}, later: {}, held: null, joined: false, anew: true, first: {} });
            together.isNow(share);
            [share.dirty, share.tell, share.stays].forEach((of) => of.clear());
            const carried = form.watchCarried_ || {};
            // what a user who left saved is what they made of what they left, as long as nobody else saved another
            Object.keys(share.owed).forEach((name) => {
                const { value } = share.owed[name];
                if (alike(together.began(share, name), value)) { if (!wasIn && together.long(share, name) && own(share.owed[name], "base") && alike(share.owed[name].base, share.known[name])) share.stays.add(name); return; }
                // what they typed since they made of what they saved
                if (!wasIn && own(carried, name) && together.long(share, name)) { share.known[name] = value; delete share.flying[name]; }
                delete share.owed[name];
            });
            [share.known, share.flying, share.versions, share.chosen].forEach((of) => {
                const names = of instanceof Set ? Array.from(of) : Object.keys(of);
                names.forEach((name) => { if (!own(carried, name) && !share.stays.has(name)) { if (of instanceof Set) of.delete(name); else delete of[name]; } });
            });
            if (share.sent) share.sent.anew = true;
        },
        // The same of a form that stayed and took other first values.
        anew(form) {
            const share = together.of(form);
            if (!share) return;
            if (share.joined) together.flush(share, true);
            together.madeAnew(share);
            if (together.wanted(share)) together.join(share);
        },
        // The forms of a part that is as it was are of its new load too.
        stays(part) { together.shares.forEach((share) => { if (part && share.form && watch.partOf(share.form.vm) === part) share.load = part.load; }); },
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
            if (share.joined) {
                together.flush(share, true);
                Object.keys(share.fields).forEach((name) => { if (!own(share.from, name)) share.from[name] = together.began(share, name); });
            }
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
        formOf(coEdit) {
            const share = together.shares.get(String(coEdit || "").split(" ")[0]);
            return share && share.form ? share.form.vm : null;
        },
        // The page has its socket (watch.start).
        start() {
            if (together.started || !watch.client) return;
            together.started = true;
            watch.client.registerListener("ALL", together.hear);
            watch.client.onState((state) => {
                if (state === "open") together.shares.forEach((share) => { Object.assign(share, { joined: false, asked: 0, waits: false }); if (together.wanted(share)) together.join(share, 300); });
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
            // the server knows whether that load of the page has what the record has now
            const load = ["join", "set", "record"].includes(kind) ? { load: together.loadOf(share) } : null;
            // the server knows a frame by its first name
            client.send(Object.assign({ form: kind, tab: watch.tab, key: share.key }, load, more));
            return true;
        },
        // The load of the part of the page that the form was made with; 0 when what that shows is known to be older than the record.
        loadOf(share) {
            const part = share.form ? watch.partOf(share.form.vm) : null;
            return part && part.load === share.load && !part.pending && !(part.told && part.told.changed) ? part.load : 0;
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
                const no = ++together.joins;
                if (together.send(share, "join", { kinds: Object.keys(kinds), no })) share.asked = no;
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
            share.sendTimer = null;
            if (share.joined) together.flush(share, true);
            // one whose join was not answered yet is in the room by then
            if (share.joined || share.asked) together.send(share, "leave");
            // what the others typed stays in the form, as the user's own from now on
            if (share.form) Object.keys(share.put).forEach((name) => { if (share.form.vm.watchAuto_) delete share.form.vm.watchAuto_[name]; });
            Object.assign(share, { joined: false, asked: 0, peers: [], saving: "", later: {}, held: null, put: {} });
            share.dirty.clear();
            share.tell.clear();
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
                Object.assign(share, { joined: false, asked: 0 });
                share.peers = [];
                if (["unknown", "lapsed", "gone"].includes(message.why)) { if (together.wanted(share)) together.again(share); }
                else together.end(together.recordOf(share));
            } else if (!share.joined) return;
            else if (form === "set") together.take(share, message.field, message.value, message.version);
            else if (form === "ack") together.acked(share, message);
            else if (form === "peers") share.peers = message.peers || [];
            else if (form === "saving") {
                share.saving = message.by;
                together.savingEnds(share);
            } else if (form === "saved") together.savedBy(share, message);
            else if (form === "busy" && message.field) setTimeout(() => together.typed(share, message.field), 5 * SECOND);
            together.tells(share);
            together.mark(share);
            together.draw();
        },

        // A save that nobody says the end of is not waited for.
        savingEnds(share) {
            clearTimeout(share.savingTimer);
            if (share.saving) share.savingTimer = setTimeout(() => { share.saving = ""; together.draw(); }, SAVING);
        },

        // ---- values ----

        // The value of a field as it is sent; undefined for one that is not finished, or not shared.
        value(share, name) {
            const kind = kindOf(share.fields[name]);
            return kind && share.form ? kind.of.out(share.form.vm.fields[name], kind.mask) : undefined;
        },
        long: (share, name) => share.fields[name] === "long",
        // What a form showed in a field, as it is sent.
        sentAs(share, name, shown) {
            const kind = kindOf(share.fields[name]);
            return kind && shown !== undefined ? kind.of.out(shown, kind.mask) : undefined;
        },
        // What a field came with; a text a control put in (a default) is not the user's: each who has the form open got it.
        began(share, name) {
            const form = share.form.vm;
            const kind = kindOf(share.fields[name]);
            const value = kind ? kind.of.out(own(share.first, name) ? share.first[name] : together.shownFirst(form, name), kind.mask) : undefined;
            return value === undefined ? null : value;
        },
        shownFirst: (form, name) => (own(form.watchAuto_ || {}, name) ? form.watchAuto_[name] : form.fieldsOriginal[name]),
        // The value the draft has of a field that is not saved, as far as is known.
        unsaved(share, name) {
            const [at, safe] = [share.versions[name], share.safe[name]];
            return !!at && !(safe && !later(at.version, safe));
        },
        // Whether a field shows what another put there.
        theirs: (share, name) => !!share.form && own(share.put, name) && alike(share.put[name], share.form.vm.fields[name]),
        // Whether the form is of a page that was read before the user's own save was answered: what it shows may be what the record had
        // before that. The page is looked at again, once, and says then what the record has.
        isPast(share) {
            const part = watch.partOf(share.form.vm);
            const passed = !!part && !!part.passed && !part.once;
            if (passed && part.passed !== "asked") {
                part.passed = "asked";
                watch.look(part);
            }
            return passed || together.wasPast(share);
        },
        // The same of the form alone.
        wasPast: (share) => !!share.past && share.past.form === share.form.vm,
        // The page was read since: where it shows another value than the user saved, somebody saved that after them, so the version in
        // the draft is not what the record has.
        isNow(share) {
            const { saved } = share.past || {};
            share.past = null;
            if (saved) Object.keys(share.saves).forEach((name) => { if (!alike(together.sentAs(share, name, saved[name]), together.began(share, name))) delete share.saves[name]; });
        },
        // What the record has goes to the room after what the user typed, and once their own save was answered.
        tells(share) {
            if (!share.joined || !share.form || share.sent || !share.tell.size) return;
            const past = together.isPast(share);
            share.tell.forEach((is, name) => {
                if (share.dirty.has(name) || (past && is !== "own")) return;
                share.tell.delete(name);
                together.record(share, name, share.record[name], is === "own");
            });
        },
        // is: a longer text that the user saved, and what the draft has of it may be another: their next change is made in this.
        record(share, name, value, is) {
            const what = Object.assign({ field: name, value }, is ? { own: true } : null);
            if (!tooLarge(what)) together.send(share, "record", what);
        },
        // The page was looked at, and is as it was: the record has what it had.
        looked(part) {
            together.stays(part);
            together.shares.forEach((share) => {
                if (!share.form || watch.partOf(share.form.vm) !== part) return;
                together.isNow(share);
                if (!share.joined) return;
                Object.keys(share.fields).forEach((name) => {
                    if (!together.unsaved(share, name)) return;
                    share.record[name] = together.began(share, name);
                    share.tell.set(name, "read");
                });
                together.tells(share);
            });
        },
        // The user was asked, and chose what another put in the field: that is their own now, whatever the record gets.
        chose(form, name) {
            const share = together.of(form);
            if (!share || !own(share.fields, name)) return;
            if (!share.joined && !share.asked) { [share.known, share.flying, share.versions].forEach((of) => { delete of[name]; }); return; }
            if (form.watchAuto_) delete form.watchAuto_[name];
            delete share.put[name];
            const nothing = share.joined && !share.flying[name] && !together.unsaved(share, name);
            if (nothing && own(share.record, name) && !alike(share.record[name], share.known[name])) {
                share.known[name] = share.record[name];
                together.forget(share, name);
                together.changed(form);
            } else share.chosen.add(name);
        },
        // The draft is here (values, not saved yet): what the others typed goes in, what the user typed since they were told last
        // goes out, and a short field that has both is asked about. A field the draft has nothing of was saved (kept: with what), or
        // the draft is a new one, as nobody was in the room for a while.
        joined(share, message) {
            if (!share.form) return;
            // the answer to a join from before the user stopped, or to one that was sent again
            if (!together.wanted(share) || (message.join && message.join !== share.asked)) return;
            // the server says all anew, as some of it did not go through
            if (share.joined && message.draft && share.draft === message.draft) { together.toldAgain(share, message); return; }
            const form = share.form.vm;
            // what was heard of a draft that is gone says nothing of what this one has, nor do its versions
            const gone = !!share.draft && !!message.draft && share.draft !== message.draft;
            if (gone) share.saves = {};
            const { known: before, flying: flew, versions, owed, saves, anew, posted, chosen, stays, over, from, record } = share;
            // the record may have been changed since the page was read, by another, or by the user's own save that is on its way
            const anothers = message.old !== false;
            const old = anothers || !!share.sent;
            // or was answered since: a field that shows another value than it had says nothing of the record
            const past = together.wasPast(share) ? share.past.saved : {};
            // a field written in a way this page does not know is left alone
            const fields = Object.fromEntries(Object.entries(message.fields || {}).filter(([, kind]) => kindOf(kind)));
            Object.assign(share, { joined: true, tries: 0, draft: message.draft || "", fields, versions: {}, flying: {}, later: {}, held: null, known: {}, whole: {}, refused: {}, owed: {}, safe: {}, seen: {}, record: {}, posted: {}, over: {}, from: {},
                chosen: new Set(), stays: new Set(), anew: false, peers: message.peers || [], offers: [], saving: message.saving || "", focus: "" });
            share.dirty.clear();
            share.tell.clear();
            together.savingEnds(share);
            const typed = new Set(watch.typedNames(form));
            const values = message.values || {};
            const isSaved = (name) => !message.saved || message.saved.includes(name);
            const [told, of, saved, texts] = [{}, {}, {}, {}];
            Object.keys(share.fields).forEach((name) => {
                const long = together.long(share, name);
                const mine = together.value(share, name);
                const users = typed.has(name);
                const [value, version] = own(values, name) ? values[name] : [undefined, null];
                const began = together.began(share, name);
                share.record[name] = began;
                const isOlder = own(past, name) && !alike(together.sentAs(share, name, past[name]), began);
                // of a form made again only what the user typed goes on, and what they saved of what they left
                const knew = (own(flew, name) || own(before, name)) && (!anew || users || stays.has(name));
                const owes = own(owed, name) ? owed[name] : null;
                const heard = knew && !gone;
                // a change on its way when the connection was lost is in the draft, or not
                const isIn = (one) => (message.arrived !== undefined ? (message.arrived || {})[name] >= one.no : long ? message.had >= one.no : version && alike(value, one.value));
                const flying = flew[name];
                const last = flying && flying.sent.concat(flying).reverse().find(isIn);
                const madeOf = !knew ? began : last ? last.value : flying ? flying.base : before[name];
                // whether that is of a draft, and not only of the record
                const drafted = !!last || own(versions, name);
                // the others were told nothing since the user saved, but for a change that did not arrive
                const nothingSince = !!owes && own(owes, "base") && ((own(before, name) && alike(owes.base, before[name])) || (knew && alike(owes.base, madeOf)));
                // the record has what they saved, and what they typed since is made of that: the draft may know of neither
                const hasSaved = !!owes && alike(owes.value, began);
                const base = heard && !(long && !drafted && !old && hasSaved) ? madeOf : began;
                if (long && owes && !alike(owes.value, base)) texts[name] = owes.value;
                // what they typed since a save is made of that, and that of what the others know
                const via = long && nothingSince && !alike(owes.value, base) ? owes.value : undefined;
                const changed = mine === undefined ? users : (users || heard) && (via !== undefined || !alike(mine, base));
                const due = (from) => { share.known[name] = from; together.typed(share, name); };
                // what the record had when the user's text was made of it
                const text = own(from, name) ? from[name] : own(record, name) ? record[name] : began;
                // the draft may not have what it has since, and be gone before it does
                if (version && long && !alike(text, began) && !alike(base, began) && lacks(value, began)) share.from[name] = text;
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
                    // the others see what was saved since the user chose, or since they saved what they typed on in
                    const since = chosen.has(name) || (own(posted, name) && alike(posted[name], began));
                    if (anew && users && since && !alike(mine, began)) { due(began); return; }
                    if (own(message.kept || {}, name)) {
                        const [keptValue, at] = message.kept[name];
                        // somebody saved it since who was not in the room: the page has that
                        const isRecords = !old && !isOlder && !alike(keptValue, began);
                        const is = isRecords ? began : keptValue;
                        // the user's own save, of which the room was not told, went over it, and they never saw it
                        if (isRecords && own(over, name) && alike(over[name].of[1], began) && !alike(together.sentAs(share, name, over[name].came), keptValue)) of[name] = over[name].of;
                        share.safe[name] = at;
                        // a value that the form was made with, the user has seen before they saved another
                        if (share.sent && alike(together.sentAs(share, name, share.sent.came[name]), is)) share.sent.seen[name] = at;
                        // a longer text goes on in what the record has, also where nothing was typed yet: the version is that of
                        // the text that was saved before, and a change sent by it would be put in that
                        if (long && isRecords) together.standsIn(share, name, base, is);
                        // what was typed since goes in what the others saved meanwhile
                        else if (changed && long) together.now(share, name, base, is, at, via);
                        else takes(is, at);
                        if (!changed) saved[name] = form.fields[name];
                        return;
                    }
                    // the page has another text by now than the user's was made of
                    const madeIn = gone ? text : madeOf;
                    if (long && users && knew && !owes && !alike(madeIn, began)) together.standsIn(share, name, madeIn, began);
                    // of a draft that is gone a longer text goes on with all that it had
                    else if ((users || (gone && knew && long && !alike(mine, began))) && !isSaved(name)) due(began);
                    else if (changed && isSaved(name)) due(base);
                    else if (gone && !long && together.theirs(share, name)) {
                        // who put it there sends it again, when they have it still
                        share.known[name] = began;
                        together.put(share, name, began);
                    } else {
                        share.known[name] = mine === undefined ? null : mine;
                        if (users && heard && message.saved && isSaved(name)) saved[name] = form.fields[name];
                    }
                    return;
                }
                // a save of the user's own had it, which the draft is told, and what was saved
                const had = own(saves, name) && !later(version, saves[name]);
                if (had || (owes && (alike(value, owes.value) || (owes.flying !== undefined && alike(value, owes.flying))))) {
                    share.versions[name] = { version, value };
                    share.known[name] = value;
                    // whether that holds the page says when it is looked at again
                    if (!isOlder) told[name] = version;
                    if (!anothers) share.tell.set(name, "read");
                    // what they took out since that save, which has left what was there before it, is taken out of what was saved
                    if (long && users && nothingSince && alike(mine, value) && !alike(owes.value, value)) { delete share.versions[name]; due(owes.value); return; }
                    if (mine === undefined || alike(mine, value)) return;
                    // another's came since that save, and the draft has it not any more: only what the user typed since is theirs
                    if (!long && !changed && together.theirs(share, name)) { together.put(share, name, value); return; }
                    if (long && drafted && heard && !nothingSince && !alike(base, value)) { together.now(share, name, base, value, version); return; }
                    if (!users) share.owed[name] = { value: mine };
                    together.typed(share, name);
                    return;
                }
                // made in what the record has, which may be new to the draft: the server puts both in that, and answers with it. Also
                // when the record is another by the user's own save, which is on its way
                const stands = long && mine !== undefined && alike(base, began) && !alike(base, value);
                if (stands && ((!anothers && changed) || ((!anothers || share.sent) && lacks(value, began)))) {
                    // which the form does not show before
                    share.later[name] = { version, value };
                    due(base);
                    return;
                }
                if (!anothers && (long || alike(value, began))) share.tell.set(name, "read");
                if (long) together.now(share, name, base, value, version, via);
                else takes(value, version);
            });
            // what the user saved goes in with their change, or is told
            Object.keys(texts).forEach((name) => { share.record[name] = texts[name]; share.tell.set(name, share.dirty.has(name) ? "own" : "read"); });
            // the others wait for a save that was answered while the form was made again
            const waits = share.waits && !share.sent;
            if (waits) share.waits = false;
            if (waits || Object.keys(told).length || Object.keys(of).length) together.send(share, "saved", { ok: true, fields: told, of, load: together.loadOf(share) });
            // what others saved while the page was away it stands on, and takes as if it was now
            if (Object.keys(saved).length) together.stands(share, saved);
        },
        // The user's text, made of base, goes on in this one of the record, which is no version of the draft.
        standsIn(share, name, base, record) {
            together.now(share, name, base, record, "");
            together.forget(share, name);
        },
        // The latest version of a field that the user has seen.
        lastSeen: (share, name) => [share.versions[name] && share.versions[name].version, share.safe[name], share.seen[name]].filter((one) => one).reduce((one, two) => (one && !later(two, one) ? one : two), ""),
        // The value of a field is made of one that is no version of the draft.
        forget(share, name) {
            share.seen[name] = together.lastSeen(share, name);
            delete share.versions[name];
            delete share.safe[name];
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
                // saved before the user was in the room: the page has it, or what was saved since
                if (own(kept, name) && !share.versions[name] && !flying) return;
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
                // who made it may not know what was saved: the room is told once what the record has, or the user's change is made
                // in that, and the answer has all three
                const known = share.record[name];
                // one waits for that already
                const waits = !!share.later[name] && !share.flying[name];
                if (waits && lacks(value, share.known[name])) {
                    share.later[name] = { version, value };
                    together.typed(share, name);
                    return;
                }
                if (waits) delete share.later[name];
                if (!together.unsaved(share, name) && own(share.record, name) && lacks(value, known)) {
                    if (!share.versions[name] && !share.flying[name] && known === share.known[name] && together.value(share, name) !== undefined) {
                        share.later[name] = { version, value };
                        together.typed(share, name);
                        return;
                    }
                    share.tell.set(name, "read");
                }
                // the answer to the change on its way comes first: it says where that went
                if (share.flying[name]) share.later[name] = { version, value };
                else together.now(share, name, share.known[name], value, version);
                return;
            }
            share.versions[name] = { version, value };
            // the user's own value is on its way: it is the later one
            if (share.flying[name] || share.dirty.has(name)) return;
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
        // via: what they saved of base, which they typed on in, as long as the others told no more since.
        now(share, name, base, value, version, via) {
            const owes = share.owed[name];
            if (via === undefined && owes && own(owes, "base") && alike(owes.base, base) && !alike(owes.value, base)) via = owes.value;
            const mine = together.value(share, name);
            const all = via === undefined ? merge(base, mine, value) : merge(via, mine, merge(base, via, value));
            // the others told more: the draft may have this text again, which is no change of theirs to what was saved
            if (owes && own(owes, "base") && !(alike(owes.base, base) && alike(owes.base, value))) delete owes.base;
            // the room has what the record had since
            if (own(share.from, name) && !lacks(value, share.record[name])) delete share.from[name];
            // a text the user typed in stays theirs, whatever another puts beside that
            const users = mine !== base || watch.typedNames(share.form.vm).includes(name);
            share.known[name] = value;
            share.versions[name] = { version, value };
            if (all !== mine) together.put(share, name, all, users);
            if (all !== value) together.typed(share, name);
        },
        // Put another's value in the form. It is not what the user typed (watch.typedNames), unless something in it is (users).
        put(share, name, value, users) {
            const form = share.form.vm;
            const kind = kindOf(share.fields[name]);
            const shown = kind.of.into(value, kind.mask);
            const control = together.long(share, name) ? watch.control(form, name) : null;
            if (control && control === root.document.activeElement && typeof control.selectionStart === "number") together.keepPlace(control, shown);
            if (!own(share.first, name)) share.first[name] = copy(together.shownFirst(form, name));
            if (users) {
                delete share.put[name];
                if (form.watchAuto_) delete form.watchAuto_[name];
            } else {
                share.put[name] = shown;
                form.watchAuto_ = Object.assign({}, form.watchAuto_, { [name]: copy(shown) });
            }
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
                together.typed(share, name);
            });
        },
        typed(share, name) {
            share.dirty.add(name);
            // a very long text goes to the others whole, so less often
            const wait = share.hurry ? 0 : together.TYPED + (together.long(share, name) ? String(share.known[name] || "").length / 32 : 0);
            if (share.hurry) { clearTimeout(share.sendTimer); share.sendTimer = null; }
            if (!share.sendTimer) share.sendTimer = setTimeout(() => together.flush(share), wait);
        },
        // Send what is due. last: the user leaves, so the next change does not wait for the answer to the one before.
        flush(share, last) {
            clearTimeout(share.sendTimer);
            share.sendTimer = null;
            const names = Array.from(share.dirty);
            share.dirty.clear();
            if (!share.joined || !share.form) return;
            names.forEach((name) => {
                const value = together.value(share, name);
                // the answer is to bring the others' text, whether there is something to send or not
                const asks = !!share.later[name] && !share.flying[name];
                if (value === undefined || (alike(value, share.known[name]) && !asks)) return;
                const before = share.known[name];
                let what = { value };
                if (together.long(share, name)) {
                    // the next change when this one's place is known (acked)
                    if (share.flying[name] && !last) return;
                    const at = share.flying[name] ? null : share.versions[name];
                    const places = changesOf(before, value);
                    what = Object.assign({ edit: places.length > MOST_PLACES ? [changeOf(before, value)] : places.length ? places : [[0, 0, ""]] }, at && !share.whole[name] ? { base: at.version } : { from: before },
                        share.flying[name] ? { next: share.flying[name].no } : null);
                }
                const no = ++together.no;
                const unanswered = share.flying[name];
                share.known[name] = value;
                delete share.refused[name];
                // of changes that were not answered nobody knows which arrived: the base is that of the first
                share.flying[name] = { no, value, base: unanswered ? unanswered.base : before, sent: unanswered ? unanswered.sent.concat({ no: unanswered.no, value: unanswered.value }) : [] };
                if (tooLarge(what)) { together.acked(share, { form: "ack", field: name, no }); return; }
                // no socket now: it is told apart from the draft when the page is back in the room
                if (!together.send(share, "set", Object.assign({ field: name, no }, what))) {
                    share.known[name] = before;
                    if (unanswered) share.flying[name] = unanswered; else delete share.flying[name];
                }
            });
            together.tells(share);
        },
        acked(share, message) {
            const flying = share.flying[message.field];
            if (!flying || flying.no !== message.no) return;
            const name = message.field;
            delete share.flying[name];
            const next = share.later[name];
            delete share.later[name];
            const was = share.versions[name];
            if (message.refused && message.version) {
                // refused with the text there is, as it was made in one of the draft that is not known any more
                if (was) share.tell.set(name, "read");
                // or in the text of a page that is older than the record by now, which tells what that has when it was read again. When
                // that is by the user's own save, which is on its way, what the draft lacks nobody took out: the change is sent again
                // after the answer
                else if (share.sent && share.form && together.long(share, name) && lacks(message.value, flying.base)) {
                    share.later[name] = next && later(next.version, message.version) ? next : { version: message.version, value: message.value };
                    share.known[name] = flying.base;
                    share.refused[name] = flying.value;
                    return;
                }
            }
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
            if (message.version) {
                // refused at the version it was made in: the server does not know that, and gets the text itself
                if (message.refused && was && was.version === message.version) share.whole[name] = true; else delete share.whole[name];
                if (!message.refused) share.told.delete(name);
            }
            if (next && share.form && (!share.versions[name] || later(next.version, share.versions[name].version))) together.now(share, name, share.known[name], next.value, next.version);
            together.settle(share, name);
        },
        // The server has the last change of a field, which was on its way when the user saved it: it is told that this is saved.
        settle(share, name) {
            const at = share.versions[name];
            if (!own(share.owed, name) || !at || !alike(at.value, share.owed[name].value)) return;
            delete share.owed[name];
            together.send(share, "saved", { ok: true, fields: { [name]: at.version }, load: together.loadOf(share) });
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
            const [shown, came, was] = [{}, {}, {}];
            // before what is typed goes, as the room is told nothing of the record from now on
            const sent = share.sent = { load: together.loadOf(share), anew: false, came, seen: {} };
            if (share.joined) together.flush(share);
            Object.keys(form.fields).forEach((name) => {
                shown[name] = copy(form.fields[name]);
                came[name] = copy(own(share.first, name) ? share.first[name] : together.shownFirst(form, name));
            });
            Object.keys(share.fields).forEach((name) => {
                const [flying, at] = [share.flying[name], share.versions[name]];
                was[name] = { flying: flying && flying.value, version: at && at.version, seen: together.lastSeen(share, name), base: share.known[name], ahead: !!flying || !alike(share.known[name], together.value(share, name)) };
            });
            // the rest of a text whose change is on its way goes as soon as that is answered
            if (share.joined) { share.waits = together.send(share, "saving"); share.hurry = true; }
            return (ok) => {
                share.hurry = false;
                if (share.sent === sent) share.sent = null;
                const [fields, of, owns] = [{}, {}, {}];
                const now = share.form && share.form.vm;
                if (ok && now === form) Object.keys(shown).forEach((name) => { share.first[name] = copy(shown[name]); });
                if (ok) share.past = now && now !== form ? { form: now, saved: shown } : null;
                // the page may have come into the room meanwhile, and know only now which fields are shared
                if (ok && now) Object.keys(share.fields).forEach((name) => together.wasSaved(share, name, shown[name], Object.assign({ ahead: true, anew: sent.anew }, was[name], own(sent.seen, name) ? { seen: sent.seen[name] } : null), fields, of, owns));
                if (ok && share.joined) share.savedAt = watch.now();
                if (share.joined) together.send(share, "saved", { ok: !!ok, fields, of, load: sent.load }); else if (ok) share.over = Object.fromEntries(Object.keys(of).map((name) => [name, { of: of[name], came: came[name] }]));
                if (share.joined) share.waits = false;
                // the server takes the page for one of the record as it is again
                if (share.joined && now) Object.keys(share.later).filter((name) => !share.flying[name]).forEach((name) => { delete share.refused[name]; together.typed(share, name); });
                // after the versions that are saved, which may be of what the user had before
                if (share.joined) Object.keys(owns).forEach((name) => together.record(share, name, owns[name], true));
                // what the user typed since is new to the others
                if (now) together.changed(now);
                together.tells(share);
            };
        },
        // A field was saved with what it showed as the form was sent (one: what is known of it then). fields: the versions that are
        // saved by that; of: of a short one what was saved, and the version of the draft the user had seen. owns: of a longer one what was
        // saved, which the draft may have in another version.
        wasSaved(share, name, shown, one, fields, of, owns) {
            const long = together.long(share, name);
            const kind = kindOf(share.fields[name]);
            const value = shown === undefined ? undefined : kind.of.out(shown, kind.mask);
            if (value === undefined) return;
            if (!long) of[name] = [one.seen || "", value];
            const now = together.value(share, name);
            const [there, flying] = [share.versions[name], share.flying[name]];
            const unsaved = together.unsaved(share, name);
            // what another saved meanwhile is shown, and which of the two the record has the page is to say
            const part = !alike(now, value) && !unsaved && together.theirs(share, name) ? watch.partOf(share.form.vm) : null;
            if (part) part.passed = true;
            // what another set meanwhile, while the user's own was to be sent, which is saved now; the user's own is not another's
            if (!long && share.dirty.has(name) && !flying && alike(now, value) && unsaved && !alike(there.value, value) && !alike(there.value, share.known[name])) {
                share.dirty.delete(name);
                share.known[name] = there.value;
                together.put(share, name, there.value);
                return;
            }
            // with nothing else in the draft the others have what was saved, and what was typed since is new to them
            // the draft that came as the user joined is to be shown in the answer to their change, which is still to be sent
            const came = !flying && !!share.later[name];
            const nothing = !came && !flying && !unsaved;
            // of a save from before the fields were known: whether it had something that the record had not
            const ahead = one.ahead && (own(one, "base") || !own(share.record, name) || !alike(share.record[name], value));
            const isTyped = alike(now, value) || !one.anew || watch.typedNames(share.form.vm).includes(name);
            if (share.joined && nothing && isTyped && !together.theirs(share, name)) {
                // unless another's saved text came in it meanwhile: the page says which was saved last
                if (own(one, "base") ? alike(share.known[name], one.base) : !there) {
                    share.known[name] = value;
                    together.forget(share, name);
                    // there is no more to be sent
                    if (alike(now, value)) share.dirty.delete(name);
                } else share.posted[name] = value;
            }
            const had = share.tell.get(name) === "read" && alike(share.record[name], value);
            share.record[name] = value;
            delete share.from[name];
            if (ahead && long) {
                // with nothing in the draft that the user knows of, what another put there now is to get it, and so it is when the
                // record had it before, as the user came
                if (nothing || had) share.tell.set(name, "read"); else if (came) share.tell.set(name, "own"); else { share.tell.delete(name); owns[name] = value; }
            }
            // the value is made of the draft's at that version, whatever it is; one set by another since is not saved
            const at = share.versions[name];
            const is = !!at && alike(at.value, value);
            const version = is ? at.version : one.version;
            // base: when the others were told no more since, what was typed then is made of value
            if (!is && ahead) share.owed[name] = Object.assign({ value, flying: one.flying }, own(one, "base") ? { base: one.base } : null);
            // that it is, the server says, which knows whether another saved since
            if (version) { share.saves[name] = version; fields[name] = version; }
        },
        // Whether a form made anew takes what the user typed as it is, without a question: what others typed or saved beside it comes
        // from the room, always of a longer text, and of another field just after a save of those who edit it together.
        settled(form, name) {
            const share = together.shares.get(String(form.coEdit || "").split(" ")[0]);
            const knows = !!share && share.joined && (own(share.known, name) || own(share.flying, name));
            return knows && (together.long(share, name) || watch.now() - share.savedAt < 20 * SECOND);
        },
        // Another's save is over: what it saved is what the form stands on, and the page it changed is taken by itself.
        savedBy(share, message) {
            // own: the server's word that what the user saved is saved
            if (!message.own) { share.saving = ""; clearTimeout(share.savingTimer); }
            if (!message.ok || !share.form) return;
            together.standOn(share, message.fields || {});
            if (!message.own) share.savedAt = watch.now();
        },
        // These fields were saved, each as it was at a version.
        standOn(share, fields) {
            const saved = {};
            Object.keys(fields).forEach((name) => {
                if (!share.safe[name] || later(fields[name], share.safe[name])) share.safe[name] = fields[name];
                const [at, value] = [share.versions[name], together.value(share, name)];
                // half a date is not what was saved
                if (!at || later(at.version, fields[name]) || value === undefined || !alike(value, at.value)) return;
                saved[name] = share.form.vm.fields[name];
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
