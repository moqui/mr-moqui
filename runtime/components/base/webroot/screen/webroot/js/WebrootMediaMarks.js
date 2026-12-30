/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

/*
 * The marks and notes that a person makes in a book or at a time of an audiobook, sent to the server (docs/ui/Qvt-Client.md, Marks and
 * notes): what every page that has such marks shares, so that none of them loses a note. WebrootVue.qvt.js has the first line of
 * moqui.mediaMarks and loads this file by its ready().
 *
 * Each mark is shown at once and goes to the server with a key of this page's (ref), by which one that is sent twice is one. Until the server
 * has the very text, it is shown as not saved and kept in this browser as drafts are (sealed, and gone with a sign-out, which asks first), as is
 * a note that is still being typed. It goes again with the connection, after a while, and as the page is opened the next time.
 * With a change goes what the person knew the mark as, and what was sent of it since without an answer (known): one that was changed elsewhere is
 * not replaced, nor is one that was taken away there made anew by itself: what was typed is a mark of its own beside it.
 */
(function (root) {
    "use strict";

    const moqui = root.moqui || (root.moqui = {});
    const marks = moqui.mediaMarks = moqui.mediaMarks || {};
    const L = (text, values) => moqui.t(text, values);
    // how long the server may take, when it is tried again, and how soon what is typed is kept in the browser. A page's spec makes them short
    const TIMES = marks.TIMES = { askMs: 30000, retryMs: 30000, draftMs: 300, tellMs: 10000 };
    // one of the prefixes for which a sign-out asks first (moqui.drafts.IMPORTED)
    const DRAFT = "home.book.note.";
    const newKey = marks.newKey = () => Array.from(root.crypto.getRandomValues(new Uint8Array(12)), (byte) => byte.toString(16).padStart(2, "0")).join("");

    /**
     * The marks of one edition in one page. The page has the lists and draws them; here is what waits, how it is sent, and what is kept.
     * - editionId, and title: what the person is told of one that is not saved when the page is gone
     * - lists: the names of the page's lists, the first that of a mark with a color. read(name), write(name, list)
     * - placeOf(one): of a mark what is sent with a new one, and what it is drawn by
     * - send(action, id, fields, {signal}): action is save, remove or putBack; without an id the mark is new, by fields.ref. It answers with
     *   {id, note, color, isRemoved, isChangedElsewhere} as save#MediaBookmark has them, and fields.wasList has to go to it, also for a new one
     * - tell(notice): as $q.notify takes it. mayUndo(mark): whether one that is taken away is offered back
     */
    marks.open = ({ editionId, title, lists, read, write, placeOf, send, tell, mayUndo }) => {
        const [colored, plain] = lists.length > 1 ? lists : [null, lists[0]];
        // by the key, {key, slot (of its draft), ref, id (by the server), name (of its list), base (its place), fields (color and note that go), typed (a note that nobody saved),
        // known ([{note, color}]: as the person saw it first, then what was sent since without an answer), shown (as the server has it, under what waits)}
        const unsent = new Map(), ids = new Map(), saved = new Map();
        // by its id each that was shown, for one that is taken away elsewhere while the person writes to it
        const seen = new Map();
        const remember = () => lists.forEach((name) => read(name).forEach((mark) => seen.set(mark.id, { name, mark })));
        let isGone = false, retryTimer = 0;

        const isOf = (entry) => (one) => one.id === entry.key || (!!entry.id && one.id === entry.id);
        const waitingOf = (id) => unsent.get(id) || Array.from(unsent.values()).find((one) => one.id === id) || null;
        const newEntry = (key, one) => {
            const id = ids.get(key) || null;
            return { key, slot: key, ref: id ? newKey() : key, id, name: one.color && colored ? colored : plain, base: placeOf(one), known: id && saved.has(key) ? [saved.get(key)] : [] };
        };
        // of a mark that is shown, by the id that it has here; was: as the person had it before them
        const entryOf = (id, was) => {
            const waits = waitingOf(id);
            if (waits) return waits;
            remember();
            const { name, mark } = seen.get(id) || seen.get(ids.get(id)) || {};
            // known: with what this page saved of it since
            return mark ? { key: id, slot: newKey(), ref: newKey(), id: ids.get(id) || id, name, base: placeOf(mark), known: [was || { note: mark.note || "", color: mark.color }].concat(saved.has(id) ? [saved.get(id)] : []) } : null;
        };

        // ---- kept until it is sent ----

        const draftOf = ({ slot }) => DRAFT + editionId + "." + slot;
        const isOurs = (entry) => { const now = moqui.drafts.get(draftOf(entry)); return now == null || now === entry.kept; };
        const keepDraft = (entry) => {
            root.clearTimeout(entry.timer);
            entry.timer = 0;
            // where another tab, which restored the same one, wrote since, its text stays, and this one has a place of its own
            if (!isOurs(entry)) entry.slot = newKey();
            const { key, ref, id, name, base, fields, typed, known } = entry;
            entry.kept = JSON.stringify({ key, ref, id, name, base, fields, typed, known });
            return moqui.drafts.put(draftOf(entry), entry.kept);
        };
        // what another tab wrote is removed by that tab, once the server has it
        const dropDraft = (entry) => (isOurs(entry) ? moqui.drafts.remove(draftOf(entry)) : null);
        const forget = (entry) => {
            root.clearTimeout(entry.timer);
            entry.timer = 0;
            if (unsent.get(entry.key) === entry) unsent.delete(entry.key);
            return dropDraft(entry);
        };
        const keepTyped = () => { unsent.forEach((entry) => { if (entry.timer) keepDraft(entry); }); };

        // ---- shown ----

        // its mark in the list as it is now; now: what the server has of it
        const draw = (entry, now) => {
            const { key, name, base, fields, typed } = entry, isIt = isOf(entry), list = read(name), old = list.find(isIt) || {};
            const said = now || fields || {}, note = typed != null && !now ? typed : said.note != null ? said.note : old.note;
            if (old.id && !old.isUnsent) entry.shown = { note: old.note || "", color: old.color };
            const mark = Object.assign({}, base, old, { id: old.id || key, note, isUnsent: !now && !!(fields || typed != null) });
            if (name === colored) mark.color = said.color || old.color || base.color || "yellow";
            const at = list.findIndex(isIt), others = list.filter((one) => !isIt(one));
            others.splice(at < 0 ? others.length : at, 0, mark);
            write(name, others);
        };
        const tellApart = ({ isRemoved }, isKept) => {
            const message = !isRemoved ? L("You changed this note on another device as well. Both are kept.") : isKept ? L("You took this mark away on another device. Your note is kept as a new one.") : L("You took this mark away on another device.");
            tell({ type: "info", message, group: "home-book-apart", timeout: TIMES.tellMs });
        };
        const tellUnsent = (error) => {
            const message = error && error.isRefused ? error.message : isGone ? L("A mark or a note in {title} is not saved yet. It is sent as you open the book again.", { title }) : L("It is not saved yet, and is tried again by itself.");
            tell({ type: "warning", message, group: "home-book-unsent", timeout: 8000 });
        };

        // ---- sent ----

        const post = async (action, id, fields) => {
            const stop = new root.AbortController(), ends = root.setTimeout(() => stop.abort(), TIMES.askMs);
            try {
                const out = await send(action, id || null, fields || {}, { signal: stop.signal });
                if (!out || !out.id) throw { status: 400 };
                return out;
            } catch (error) {
                if (isLater(error)) throw error;
                const message = error.message || (error.json && error.json.errors) || L("The server did not take it. It stays here as not saved.");
                throw Object.assign(new Error(message), { status: error.status, json: { errors: message }, isRefused: true });
            } finally { root.clearTimeout(ends); }
        };
        const isLater = (error) => !(error && error.status >= 400 && error.status < 500) || [401, 408, 425, 429].includes(error.status);
        // What waits is a mark of its own, at the same place: the one that it was for was changed or taken away elsewhere (now: how it is there). Its ref is the same in each tab that has this draft, so that they make one
        const part = (entry, now) => {
            const { key, id, ref, name, base, fields, known } = entry, isIt = isOf(entry), color = (fields && fields.color) || (known[0] || {}).color;
            if (unsent.get(key) === entry) {
                unsent.delete(key);
                write(name, now.isRemoved ? read(name).filter((one) => !isIt(one)) : read(name).map((one) => (isIt(one) ? Object.assign({}, one, { note: now.note || "", color: now.color || one.color, isUnsent: false }) : one)));
                if (now.id) { ids.set(key, now.id); saved.set(key, { note: now.note || "", color: now.color }); }
            }
            Object.assign(entry, { key: newKey(), ref: id ? ref : ref + ".2", id: null, base: Object.assign({}, base, color ? { color } : {}), known: [], shown: null });
            unsent.set(entry.key, entry);
            keepDraft(entry);
            draw(entry);
            tellApart(now, true);
        };
        const sendNow = async (entry) => {
            const { fields, id, ref, base, known: wasList } = entry, isWaiting = () => unsent.get(entry.key) === entry;
            // it went with the one before, or was taken away
            if (!fields || !isWaiting()) return;
            // the server may have it though its answer is lost, so that is written first
            const said = { note: fields.note || "", color: fields.color };
            if ((said.color || fields.note != null) && !wasList.some((was) => was.note === said.note && was.color === said.color)) entry.known = wasList.slice(0, 1).concat(wasList.slice(1).slice(-8), said);
            await keepDraft(entry);
            if (!isWaiting()) return;
            const out = await post("save", id, Object.assign(id ? {} : { ref }, id ? null : base, fields, { wasList }));
            if (isWaiting() && (out.isChangedElsewhere || (out.isRemoved && (fields.note || entry.typed)))) { part(entry, out); return sendNow(entry); }
            entry.id = out.id;
            ids.set(entry.key, out.id);
            if (!isWaiting()) return;
            if (out.isRemoved) { forget(entry); write(entry.name, read(entry.name).filter((one) => one.id !== entry.key && one.id !== out.id)); tellApart(out); return; }
            if (!id) entry.ref = newKey();
            saved.set(entry.key, said);
            entry.known = [said];
            entry.shown = Object.assign({ note: out.note || "" }, entry.name === colored ? { color: out.color } : {});
            if (entry.fields !== fields) { keepDraft(entry); return; }
            entry.fields = null;
            const isDone = entry.typed == null;
            if (isDone) await forget(entry); else keepDraft(entry);
            draw(entry, isDone ? entry.shown : null);
        };
        // one after another for each mark, the newest of what waits
        const sendMark = (entry) => entry.running = (entry.running || Promise.resolve()).then(null, () => null).then(() => sendNow(entry));
        // what the server refused goes again only by the person, or at the next opening
        const later = (error) => { if (!isGone && !retryTimer && isLater(error)) retryTimer = root.setTimeout(sendUnsent, TIMES.retryMs); };
        const sendUnsent = () => {
            root.clearTimeout(retryTimer);
            retryTimer = 0;
            return Promise.all(Array.from(unsent.values()).filter((entry) => entry.fields).map((entry) => sendMark(entry).catch(later)));
        };
        const keepMark = (entry, changes, until, isFollowed) => {
            const { key } = entry, own = () => (entry.key === key ? true : { id: entry.key });
            entry.fields = Object.assign({}, entry.fields, changes);
            entry.typed = null;
            unsent.set(entry.key, entry);
            keepDraft(entry);
            draw(entry);
            const sending = sendMark(entry);
            // the page keeps a note open until it is there, and says itself when it is not
            if (until && changes.note) until(sending.then(own), entry); else if (until && isFollowed) until(sending.then(own, () => null), entry);
            return sending.then(() => true, (error) => { later(error); if (isGone || !(until && changes.note)) tellUnsent(error); return false; });
        };

        /** A new mark, {key, color, note} and its place. One with the key of one that waits, or was sent, is that one. until(promise, entry) of a note: when the server has it */
        const add = (one, until) => {
            const key = one.key || newKey(), changes = one.color ? { color: one.color, note: one.note || "" } : one.note != null ? { note: one.note } : {};
            return keepMark(unsent.get(key) || newEntry(key, one), changes, until);
        };
        /** Another color or note of one that is shown; was: as the person had it before them */
        const change = ({ id, color, note, was }, until) => {
            const entry = entryOf(id, was), changes = color === undefined ? { note } : { color, note };
            return entry ? keepMark(entry, changes, until, !!note || !!(was && was.note === note)) : null;
        };
        /** What the person types in a note before they save it, {id, was} of a mark or {key} with its place; without a note they left it */
        const type = (one) => {
            const id = one.id != null ? one.id : one.key, waits = waitingOf(id);
            if (one.note == null) {
                if (!waits || waits.typed == null) return;
                waits.typed = null;
                if (waits.fields) { keepDraft(waits); draw(waits); return; }
                forget(waits);
                if (!waits.id) write(waits.name, read(waits.name).filter((other) => other.id !== waits.key)); else if (waits.shown) draw(waits, waits.shown);
                return;
            }
            const entry = waits || (one.key ? newEntry(one.key, one) : entryOf(id, one.was));
            if (!entry) return;
            entry.typed = one.note;
            unsent.set(entry.key, entry);
            if (!entry.timer) entry.timer = root.setTimeout(() => keepDraft(entry), TIMES.draftMs);
        };
        const remove = async (id) => {
            const name = lists.find((one) => read(one).some((mark) => mark.id === id)), mark = name && read(name).find((one) => one.id === id);
            if (!mark) return;
            const entry = waitingOf(id), kept = entry && Object.assign({}, entry, { running: null, timer: 0 });
            const back = () => {
                if (kept && !kept.id) { unsent.set(kept.key, kept); keepDraft(kept); draw(kept); if (kept.fields) sendMark(kept).catch(later); return; }
                if (!read(name).some((one) => one.id === id)) write(name, read(name).concat([Object.assign({}, mark, { isUnsent: false })]));
            };
            write(name, read(name).filter((one) => one.id !== id));
            try {
                // one that is under way is there before it is taken away
                if (entry) { forget(entry); await Promise.resolve(entry.running).catch(() => null); }
                const known = (entry ? entry.id : ids.get(id) || id) || null, ref = entry ? entry.ref : null;
                if (kept) kept.id = known;
                // one that nobody sent is only here
                if (known || entry.running) {
                    const out = await post("remove", known, { ref, wasList: (entry ? entry.known : []).concat({ note: mark.note || "", color: mark.color }) });
                    if (out.isChangedElsewhere) {
                        write(name, read(name).concat([Object.assign({}, mark, { note: out.note || "", color: out.color, isUnsent: false })]));
                        tell({ type: "info", message: L("You changed this note on another device, so it stays."), group: "home-book-apart", timeout: TIMES.tellMs });
                        return;
                    }
                }
                if (mayUndo(mark, name)) tell({ type: "positive", message: L("It is gone"), group: false, timeout: TIMES.tellMs, actions: [{ label: L("Undo"), noCaps: true, handler: () => (known ? post("putBack", known) : Promise.resolve()).then(back, moqui.handleAjaxError) }] });
            } catch (error) { back(); moqui.handleAjaxError(error); }
        };

        // ---- what was not sent when the page was open before, here or in another tab ----

        const restoreOne = (entry) => {
            const { id, known, fields, typed } = entry, saidOf = (one) => ({ note: one.typed != null ? one.typed.trim() : (one.fields || {}).note, color: (one.fields || {}).color });
            const said = saidOf(entry), other = unsent.get(entry.key), mark = id && read(entry.name).find((one) => one.id === id);
            if (other && other.slot === entry.slot) return;
            const now = other ? saidOf(other) : mark ? { note: mark.note || "", color: mark.color } : null, news = now ? ["note", "color"].filter((name) => said[name] != null && said[name] !== now[name]) : [];
            // the server has it, or another draft of this browser
            if (now && !news.length) { dropDraft(entry); return; }
            // two tabs changed one mark
            if (other) { part(entry, {}); return; }
            unsent.set(entry.key, entry);
            const others = news.filter((name) => !known.some((was) => was[name] === now[name]));
            if (others.some((name) => said[name] !== (known[0] || {})[name])) part(entry, { id, note: now.note, color: now.color });
            else if (typed != null && !fields && others.length) forget(entry);
        };
        /** After the page has its lists: what this browser kept is shown again and sent. Resolves to the notes that were typed and never saved, [{key, id, was, note, base}], was: as the person had it before them */
        const restore = async () => {
            // before that no draft is found, though it is there
            await moqui.drafts.ready();
            if (isGone) return [];
            const prefix = draftOf({ slot: "" });
            moqui.drafts.keys(prefix).forEach((name) => {
                const kept = moqui.drafts.get(name);
                let entry = null;
                try { entry = JSON.parse(kept); } catch (error) { /* it is none */ }
                if (!entry || !entry.key || !entry.base || !lists.includes(entry.name)) { moqui.drafts.remove(name); return; }
                Object.assign(entry, { kept, slot: name.slice(prefix.length) });
                if (!Array.isArray(entry.known)) entry.known = [];
                restoreOne(entry);
            });
            redraw();
            sendUnsent();
            return Array.from(unsent.values()).filter((entry) => entry.typed != null).map(({ key, id, typed, base, known }) => ({ key, id, was: (known[0] || {}).note || "", note: typed, base }));
        };
        /** After the page read its lists anew: what waits is over them */
        const redraw = () => { remember(); unsent.forEach((entry) => { if (entry.fields || entry.typed != null) draw(entry); }); };

        const onHide = () => { if (root.document.visibilityState === "hidden") keepTyped(); };
        root.addEventListener("online", sendUnsent);
        root.addEventListener("pagehide", keepTyped);
        root.document.addEventListener("visibilitychange", onHide);
        /** The page goes: what is typed is kept, and what is under way goes on */
        const close = () => {
            keepTyped();
            isGone = true;
            root.clearTimeout(retryTimer);
            root.removeEventListener("online", sendUnsent);
            root.removeEventListener("pagehide", keepTyped);
            root.document.removeEventListener("visibilitychange", onHide);
        };
        return { add, change, type, remove, restore, redraw, close };
    };
})(typeof window !== "undefined" ? window : globalThis);
