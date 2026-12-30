/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

/*
 * m-book-reader: an e-book or a PDF to read in a page (docs/ui/Qvt-Client.md, Book reader). The host gives functions for what the book
 * says of itself, for one member of it and for a search in it (org.moqui.media.MediaServices, docs/interfaces/Books.md), and keeps
 * what comes out: the place, the marks, the bookmarks and the settings. WebrootVue.qvt.js loads this file, and
 * css/WebrootBookReader.css, when the first is drawn. It is of render functions, so it needs no template compiler.
 *
 * A book is a stranger's. Nothing of its markup comes into this page: each page of its spine is shown in a frame of its own
 * (js/WebrootBookFrame.js, js/WebrootBookPage.js), and what a frame says is taken as text and numbers of limited size.
 *
 * moqui.bookReader.engines has what reads a kind of file: epub, below, and pdf (js/WebrootPdfReader.js, loaded with the first PDF). Each has the
 * methods open, close, goTo, goShare, goPlace, turn, back, compare, isAt, fieldsOf, markOf, resize, applyView, applyMarks, applyFinds, unselect and
 * focus. It asks the host's functions that it needs, tells the component of what happens only while it is the component's engine, and nothing
 * once closed.
 */
(function (root) {
    "use strict";

    const moqui = root.moqui || (root.moqui = {});
    const reader = moqui.bookReader = {};
    const L = (text, values) => moqui.t(text, values);
    const h = (...args) => root.Vue.h(...args);
    const part = (name) => root.Vue.resolveComponent(name);
    const clamp = (value, low, high) => Math.max(low, Math.min(high, value));
    const wait = (ms) => new Promise((resolve) => root.setTimeout(resolve, ms));
    const versioned = (src) => src + (moqui.assetVersion ? "?v=" + encodeURIComponent(moqui.assetVersion) : "");

    // The style sheet and the positions' library, before the first reader is drawn
    let made = null;
    reader.ready = () => made || (made = Promise.all([
        moqui.loadScript("/libs/foliate/foliate.min.js", null, () => !!root.Foliate),
        new Promise((resolve) => {
            moqui.loadStylesheet("/css/WebrootBookReader.css");
            const link = Array.from(root.document.querySelectorAll("link[href]")).find((one) => one.getAttribute("href").includes("/css/WebrootBookReader.css"));
            if (!link || link.sheet) { resolve(); return; }
            ["load", "error"].forEach((type) => link.addEventListener(type, () => resolve(), { once: true }));
            root.setTimeout(resolve, 3000);
        })
    ]).then(() => reader, (err) => { made = null; throw err; }));

    // of a PDF, which has its own letters: how large its pages are, and what is done to them in the dark
    reader.PDF_SETTINGS = { flow: "scrolled", columns: 0, fit: "width", zoom: 100, theme: "auto", paper: "plain" };
    reader.SETTINGS = { flow: "paged", columns: 0, size: 100, family: "book", line: 0, margin: "normal", theme: "auto", isHyphenated: true };
    const MARKS = { yellow: [255, 213, 79], green: [129, 199, 132], blue: [100, 181, 246], pink: [240, 98, 146] };
    const COLOR_NAMES = { yellow: "Yellow", green: "Green", blue: "Blue", pink: "Pink" };
    const THEMES = {
        light: { ground: "#ffffff", text: "#1b1b1b", link: "#1a5fb4", isOwn: true, share: 0.55 },
        sepia: { ground: "#f7eedc", text: "#43352a", link: "#8a4b08", share: 0.5 },
        dark: { ground: "#17181a", text: "#d9d6d0", link: "#8ab4f8", isDark: true, share: 0.38 }
    };
    const colorsOf = (name) => {
        const { share, ...theme } = THEMES[name] || THEMES.light;
        const tint = ([r, g, b], by) => "rgba(" + r + "," + g + "," + b + "," + by + ")";
        return Object.assign({}, theme, { marks: Object.fromEntries(Object.entries(MARKS).map(([color, rgb]) => [color, tint(rgb, share)])),
            find: tint([255, 183, 77], share), found: "#ffb300", selection: tint([100, 150, 240], 0.4) });
    };

    // What a function of the host answers, or a Response of fetch in its place, as the services' answer
    const answerOf = async (run) => {
        let status = 0;
        try {
            const given = await run();
            if (!(given instanceof root.Response)) return given;
            if (given.ok) return await given.json();
            ({ status } = given);
        } catch (err) { status = statusOf(err); if (status !== 401) console.warn("m-book-reader: no answer", err); }
        return { reasonCode: status === 401 ? "signedOut" : status === 429 || status === 503 ? "busy" : "failed" };
    };
    const statusOf = (err) => Number(err && (err.status || (err.response && err.response.status))) || 0;
    // A request may be held for good, by a server or by what is between. run(signal, heard) is given up, and its signal ended, once nothing was heard of it for
    // MOST_QUIET ms: that is no answer, as of a connection that is lost.
    const MOST_QUIET = 20000;
    async function listened(run, signal) {
        const mine = new root.AbortController(), end = () => mine.abort();
        let timer = 0, giveUp = null;
        const quiet = new Promise((resolve, reject) => { giveUp = () => { reject(Object.assign(new Error("no answer"), { isQuiet: true })); end(); }; });
        const heard = () => { root.clearTimeout(timer); timer = root.setTimeout(giveUp, MOST_QUIET); };
        if (signal && signal.aborted) end(); else if (signal) signal.addEventListener("abort", end);
        heard();
        try { return await Promise.race([run(mine.signal, heard), quiet]); } finally { root.clearTimeout(timer); if (signal) signal.removeEventListener("abort", end); }
    }
    // The bytes of a Response, each part of them a sign of life; more than `most` are not taken
    async function bytesOf(answer, heard, most = Infinity) {
        if (!answer.body || !answer.body.getReader) return answer.arrayBuffer();
        const from = answer.body.getReader(), parts = [];
        let size = 0;
        for (let one = await from.read(); !one.done; one = await from.read()) { heard(); parts.push(one.value); size += one.value.byteLength; if (size > most) { from.cancel().catch(() => {}); throw Object.assign(new Error("too much"), { isMuch: true }); } }
        const all = new Uint8Array(size);
        let at = 0;
        parts.forEach((part) => { all.set(part, at); at += part.byteLength; });
        return all.buffer;
    }
    const SIGNED_OUT = "You are signed out. Sign in again, and then try again here.";

    // ---- the contents, as lines ----

    // A list of the package as lines {label, depth, spineIndex, fragment}, at most 5000
    const linesOf = (list) => {
        const lines = [];
        const walk = (some, depth) => (some || []).forEach((one) => {
            if (lines.length >= 5000) return;
            lines.push({ n: lines.length, label: String(one.label || "").slice(0, 400), depth: Math.min(depth, 6), spineIndex: one.spineIndex === undefined ? null : one.spineIndex, fragment: one.fragment || "", type: one.type });
            walk(one.children, depth + 1);
        });
        walk(list, 0);
        return lines;
    };
    // The line a place is under: the last of its page that was passed, by the ids there or how far down it is (y), else the last of a page before it
    const lineAt = (lines, index, ids, y) => {
        let found = null;
        lines.forEach((line) => {
            if (line.spineIndex === null || line.spineIndex > index) return;
            if (line.spineIndex < index ? !found || line.spineIndex >= found.spineIndex : line.y !== undefined ? line.y <= (y || 0) + 0.02 : !line.fragment || ids.includes(line.fragment)) found = line;
        });
        return found;
    };
    // Which pages of a fixed layout stand side by side: lists of {index, side}
    const spreadsOf = (items, isRtl, isPair) => {
        const [first, second] = isRtl ? ["right", "left"] : ["left", "right"];
        const units = [];
        let last = null, side = first;
        items.forEach((item) => {
            const asked = item.pageSpread;
            if (!item.isFixed || !isPair || asked === "center") { units.push([{ index: item.index, side: "center" }]); last = null; return; }
            // the first page of a book stands alone, as its cover
            side = asked === "left" || asked === "right" ? asked : !units.length ? second : last && last.length === 1 && last[0].side === first ? second : first;
            if (side === second && last && last.length === 1 && last[0].side === first) { last.push({ index: item.index, side }); last = null; return; }
            last = [{ index: item.index, side }];
            units.push(last);
        });
        return units;
    };
    Object.assign(reader, { linesOf, lineAt, spreadsOf });

    // ---- the reader of EPUB ----

    // Members at a time, and the tries of one while the server is busy
    const AT_ONCE = 3, TRIES = 7;
    // What a page may ask for in all, and say in a second
    const MOST_NEEDS = 6000, MOST_HEARD = 120;
    // A person whose browser stops at a chapter has to close the tab, and would be caught there again at the next opening. So the reader notes
    // in this browser's storage that it is about to lay a chapter out, and takes the note away when the chapter was drawn. A note that is
    // still there is of a page that ended in between: that chapter is laid out only when the person asks for it. Of the book a note has the
    // hash of its pages, of the chapter its number.
    const NOTE = "moqui.book.open.", LOAD = Date.now().toString(36) + Math.random().toString(36).slice(2, 10), NOTE_DAYS = 30, STILL = 5000;
    // those of this page that wait for an answer, and of them the ones whose chapter gives no sign of life
    const noted = new Set(), silent = new Set();
    const notes = {
        prefix: () => moqui.scopedKey(NOTE + String((moqui.config && moqui.config.userId) || "") + "/"),
        storage() { try { return root.localStorage || null; } catch (err) { return null; } },
        add(key, book, member) {
            notes.watch();
            noted.add(key);
            try { notes.storage().setItem(notes.prefix() + key, JSON.stringify({ book, member, at: Date.now() })); } catch (err) { /* no storage: nothing is noted */ }
        },
        remove(key) { silent.delete(key); if (noted.delete(key)) notes.drop([key]); },
        drop(keys) { keys.forEach((key) => { try { notes.storage().removeItem(notes.prefix() + key); } catch (err) { /* no storage */ } }); },
        keys() { try { const { length } = notes.prefix(); return moqui.storageKeys(notes.storage(), NOTE).filter((full) => full.startsWith(notes.prefix())).map((full) => full.slice(length)); } catch (err) { return []; } },
        // The chapters of a book, by their numbers, at which a page ended, each with the keys of its notes. A tab that is open beside this one
        // answers when it is asked, also one that is hidden.
        async ended(book) {
            const found = [], ended = new Map();
            notes.keys().filter((key) => !noted.has(key)).forEach((key) => {
                let one = null;
                try { one = JSON.parse(notes.storage().getItem(notes.prefix() + key)); } catch (err) { /* it is none */ }
                if (!one || !(Date.now() - one.at < NOTE_DAYS * 86400000)) notes.drop([key]);
                else if (one.book === book) found.push({ key, member: one.member, load: key.split(".")[0] });
            });
            const open = found.some((one) => one.load !== LOAD) ? await notes.others() : new Set();
            found.filter((one) => !open.has(one.load)).forEach((one) => ended.set(one.member, (ended.get(one.member) || []).concat(one.key)));
            return ended;
        },
        // Where a chapter has one thread with this page, this page stands still with it: its own last beat is then long ago. A page that is
        // hidden beats seldom; one that is being closed is hidden already, so it goes by what it was at that beat. Whoever closes the page
        // moments after it stood still had given it up, also when the chapter came in the end.
        beaten: 0, stoodAt: 0,
        beat() { if (notes.isStill()) notes.stoodAt = Date.now(); notes.beaten = root.document.hidden ? 0 : Date.now(); },
        isStill: () => !!notes.beaten && Date.now() - notes.beaten > STILL,
        channel: null, heard: new Set(), isWatched: false,
        async others() {
            notes.watch();
            if (!notes.channel) return new Set();
            notes.heard.clear();
            notes.channel.postMessage({ t: "who" });
            await wait(400);
            return new Set(notes.heard);
        },
        // Whoever leaves the page while its chapters answer has not been stopped by one. At a sign-out the shell takes the notes away
        // (WebrootVue.qvt.js).
        watch() {
            if (notes.isWatched) return;
            notes.isWatched = true;
            if (root.BroadcastChannel) {
                notes.channel = new root.BroadcastChannel(moqui.scopedKey("moqui.book"));
                notes.channel.onmessage = ({ data }) => { if (data && data.t === "who") notes.channel.postMessage({ t: "here", load: LOAD }); else if (data && data.t === "here") notes.heard.add(String(data.load)); };
            }
            root.addEventListener("pagehide", () => { const isStill = notes.isStill() || Date.now() - notes.stoodAt < 2000; Array.from(noted).forEach((key) => { if (!isStill && !silent.has(key)) notes.remove(key); }); });
        }
    };

    let readers = 0;
    // The most that the box over the words takes with a note in it, its text field as it is at first
    const NOTE_HEIGHT = 184;
    // How often a page is asked for a sign of life, and how many times it may give none
    const BEAT = 1000, MOST_SILENT = 8;
    // What styles and fonts are kept while the book is open, as most of its pages have the same
    const KEPT_BYTES = 16 * 1024 * 1024;
    const FACE = "/libs/atkinson-next/atkinson-hyperlegible-next-";
    const LATIN = "U+0000-00FF,U+0131,U+0152-0153,U+02BB-02BC,U+02C6,U+02DA,U+02DC,U+0304,U+0308,U+0329,U+2000-206F,U+20AC,U+2122,U+2191,U+2193,U+2212,U+2215,U+FEFF,U+FFFD";
    const LATIN_MORE = "U+0100-02BA,U+02BD-02C5,U+02C7-02CC,U+02CE-02D7,U+02DD-02FF,U+0304,U+0308,U+0329,U+1D00-1DBF,U+1E00-1E9F,U+1EF2-1EFF,U+2020,U+20A0-20AB,U+20AD-20C0,U+2113,U+2C60-2C7F,U+A720-A7FF";

    // `vm` is the component. The engine tells it by vm.onPlace, onSelect, onMark, onNote, onOut, onTap, onKey, onState and onChanged.
    function epub(vm) {
        let pkg = null, items = [], units = [], weights = [], whole = 1, lastLinear = -1, counts = (item) => item.isLinear;
        let holder = null, control = null, stage = { width: 0, height: 0 };
        // the number of this reader among those of the page, and the book as a note names it
        const myself = ++readers;
        let book = "";
        let lastId = 0, now = -1, isOver = false, going = 0, isPair = false;
        // by the index in the spine: {id, index, port, at, isReady, isLaid, size, place, laid (a promise)}
        const frames = new Map();
        const history = [];
        let self = null;
        // what happens in a book counts while it is the one that is open
        const tells = (name, ...given) => { if (!isOver && vm.engine === self) vm[name](...given); };

        // ---- members ----

        const queue = [], kept = new Map();
        let running = 0, keptBytes = 0;
        const signal = new root.AbortController();
        // What the host's function gives, as {text} or {bytes, contentType}; null for what is not in the book. A Response of fetch is as good.
        const asked = (path, what) => listened(async (ends, heard) => {
            let given = await vm.loadMember(path, { what, structureTag: pkg.structureTag, signal: ends });
            heard();
            const isResponse = given instanceof root.Response;
            if (isResponse) {
                if (given.status === 429 || given.status === 503) return { isBusy: true, after: Number(given.headers.get("Retry-After")) || 0 };
                if (given.status === 409) return { isChanged: true };
                if (given.status === 401) return { isSignedOut: true };
                if (given.status === 422) return { isOver: true };
                if (!given.ok) return null;
                const contentType = (given.headers.get("Content-Type") || "").split(";")[0];
                const bytes = await bytesOf(given, heard);
                given = what === "part" ? { contentType, bytes } : { contentType, text: new root.TextDecoder().decode(bytes) };
            }
            if (!given) return null;
            if (given.reasonCode === "busy") return { isBusy: true, after: 0 };
            if (given.reasonCode === "changed") return { isChanged: true };
            if (given.reasonCode === "signedOut") return { isSignedOut: true };
            if (given.reasonCode === "tooComplicated") return { isOver: true };
            if (given.reasonCode) return null;
            if (given.text !== undefined && given.text !== null && what !== "part") return { text: String(given.text), contentType: given.contentType };
            // a drawing is a picture too
            if (what === "part" && given.text) return { bytes: new root.TextEncoder().encode(given.text).buffer, contentType: given.contentType || "image/svg+xml" };
            // a buffer of the host's stays the host's: it is copied, as what a frame is given is gone from here
            const bytes = given.bytes instanceof root.ArrayBuffer && !isResponse ? given.bytes.slice(0) : given.bytes instanceof root.Blob ? await given.bytes.arrayBuffer() : given.bytes && given.bytes.buffer ? given.bytes.buffer.slice(given.bytes.byteOffset, given.bytes.byteOffset + given.bytes.byteLength) : given.bytes;
            return bytes ? { bytes, contentType: given.contentType } : null;
        }, signal.signal);
        async function fetched(job) {
            for (let tries = 1; tries <= TRIES && !isOver; tries++) {
                let found = null;
                try { found = await asked(job.path, job.what); if (vm.isOffline && !isOver) vm.isOffline = false; } catch (err) {
                    if (isOver) return null;
                    if (err.isQuiet) vm.isOffline = true;
                    const status = statusOf(err);
                    if (status === 401) { tells("onSignedOut"); return null; }
                    if (status === 422) return { isOver: true };
                    // no answer at all is tried again too
                    if (status && status !== 429 && status < 502) { console.warn("m-book-reader: " + job.path, err); return null; }
                    found = { isBusy: true, after: 0 };
                }
                if (found && found.isChanged) { tells("onChanged"); return null; }
                if (found && found.isSignedOut) { tells("onSignedOut"); return null; }
                if (!found || !found.isBusy) return found;
                await wait(found.after ? found.after * 1000 : Math.min(8000, 250 * 2 ** tries * (0.7 + Math.random() * 0.6)));
            }
            return null;
        }
        const pump = () => {
            while (!isOver && running < AT_ONCE && queue.length) {
                // what the shown pages wait for first, then the text and styles, then as asked
                let best = -1, rank = Infinity;
                queue.forEach((job, n) => { const one = (isShown(job.frame.index) ? 0 : 10) + (job.what === "part" ? 1 : 0); if (!(job.isLater && !isShown(job.frame.index)) && one < rank) { rank = one; best = n; } });
                if (best < 0) return;
                const [job] = queue.splice(best, 1);
                running += 1;
                fetched(job).then((found) => {
                    running -= 1;
                    if (found && job.what !== "page" && !isOver) keep(job.path, found);
                    job.done(found);
                    pump();
                });
            }
        };
        const keep = (path, found) => {
            const size = found.text !== undefined ? found.text.length : /font|opentype|woff|sfnt/.test(found.contentType || "") ? found.bytes.byteLength : Infinity;
            if (kept.has(path) || keptBytes + size > KEPT_BYTES) return;
            keptBytes += size;
            kept.set(path, found);
        };
        const need = (frame, path, what, isLater) => new Promise((done) => {
            if (kept.has(path)) { done(kept.get(path)); return; }
            queue.push({ frame, path, what, isLater, done });
            pump();
        });

        // ---- frames ----

        const isShown = (index) => !!units[now] && units[now].some((one) => one.index === index);
        const viewOf = () => vm.viewOf();
        const marksOf = (index) => vm.highlights.filter((one) => indexOf(one.cfi) === index).map((one) => ({ id: String(one.id), cfi: one.cfi, color: MARKS[one.color] ? one.color : "yellow", isNoted: !!one.note }));
        // What a frame was told of the look, the marks and the finds: that which came while it was laid out is told when it is
        const given = { view: () => viewOf(), note: marksOf, find: (index) => findsOf(index) };
        const tellFrame = (frame, name, isSaid) => {
            const now = given[name](frame.index), text = JSON.stringify(now);
            if (frame.given[name] === text) return now;
            frame.given[name] = text;
            if (isSaid) return now;
            if (name === "view") { sendFonts(frame); frame.port.postMessage({ t: "view", view: now }); } else frame.port.postMessage({ t: "marks", kind: name, list: now });
            return now;
        };
        const findsOf = (index) => vm.finds.filter((one) => one.spineIndex === index).slice(0, 2000).map((one) => ({ id: one === vm.found ? "found" : "", cfi: one.cfi }));
        const bySpine = new Map();
        // The number in the spine of a position, or -1
        const indexOf = (cfi) => {
            try { const parts = root.Foliate.parse(cfi), first = (parts.parent || parts)[0]; const found = bySpine.get(first[first.length - 1].index); return found === undefined ? -1 : found; } catch (err) { return -1; }
        };
        // Work and questions by their order, as many are of one moment
        let order = 0;
        const ask = (frame) => frame.port.postMessage({ t: "alive", n: order });
        // The note of a chapter goes once it was drawn; of one that is not shown, once it answers what it was asked at `until` or later
        function note(frame) { frame.until = Infinity; if (!frame.isNoted) { frame.isNoted = true; notes.add(frame.note, book, frame.index); } }
        const isUndrawn = (frame) => !!frame.seenAt && Date.now() - frame.seenAt > STILL;
        function see(frame) {
            note(frame);
            frame.seenAt = Date.now();
            // the frame has its place first
            root.requestAnimationFrame(() => root.requestAnimationFrame(() => { if (frames.get(frame.index) === frame) frame.port.postMessage({ t: "seen" }); }));
        }
        // One that nobody sees any more is not drawn
        function unsee(frame) { frame.seenAt = 0; if (frame.isNoted && frame.isLaid) { frame.until = ++order; ask(frame); } }
        // Nor is anything where the tab is hidden, but for one that somebody gave up
        const onHidden = () => frames.forEach((frame) => {
            if (!frame.port || !frame.isLaid || frame.isBad || !isShown(frame.index)) return;
            if (!root.document.hidden) { if (!frame.isDrawn) see(frame); } else if (!isUndrawn(frame)) unsee(frame);
        });
        function unnote(frame) { if (frame.isNoted) { frame.isNoted = false; notes.remove(frame.note); } }
        function ensure(index, at) {
            if (frames.has(index)) return frames.get(index);
            // one that stopped this page, or one before it, is not laid out by itself
            if (items[index].isStuck || items[index].ended) {
                const none = { id: 0, index, port: null, at, isLaid: true, isBad: items[index].isStuck ? "complicated" : "ended", laid: Promise.resolve(false), placed: Promise.resolve(), size: null, place: null };
                frames.set(index, none);
                return none;
            }
            const item = items[index], id = ++lastId, channel = new root.MessageChannel();
            const frame = { id, index, port: channel.port1, at: at || { edge: "start" }, isLaid: false, size: null, place: null, given: {}, heard: 0, needs: 0, since: Date.now(), isReady: false,
                silent: 0, began: 0, note: LOAD + "." + myself + "." + id, isNoted: false, until: 0, seenAt: 0, isDrawn: false };
            frame.laid = new Promise((resolve) => { frame.settle = resolve; });
            frame.placed = new Promise((resolve) => { frame.arrive = resolve; });
            frames.set(index, frame);
            frame.port.onmessage = ({ data }) => { if (frames.get(index) === frame && data && typeof data.t === "string" && !isFlood(frame, data)) { frame.silent = 0; heard(frame, data); } };
            control.postMessage({ t: "open", id, title: titleOf(index) }, [channel.port2]);
            placeFrames();
            frame.text = need(frame, item.path, "page");
            return frame;
        }
        // A page of a book says a few things a second, and asks for each of its files once. One that says more is closed.
        function isFlood(frame, data) {
            if (data.t === "need") frame.needs += 1;
            else {
                // so many for each second since the one before, saved up for some seconds: after the application was at work they come at once
                const time = Date.now();
                frame.heard = Math.max(0, frame.heard - (time - frame.since) * MOST_HEARD / 1000) + 1;
                frame.since = time;
            }
            if (frame.needs <= MOST_NEEDS && frame.heard <= MOST_HEARD * 10) return false;
            console.warn("m-book-reader: a page said too much and was closed", items[frame.index].path);
            lose(frame.index);
            return true;
        }
        // A page that is no longer there. Where it was shown the reader says so, and has the keys that it had.
        function lose(index) {
            const wasShown = isShown(index);
            drop(index);
            if (!wasShown) return;
            tells("onState", false, false, true);
            hold();
        }
        // One that cannot be shown. The reader says so where it is the one that is read, and not for the one after it.
        function spoil(frame, isOver) {
            Object.assign(frame, { isLaid: true, isBad: isOver || frame.isBad === "complicated" ? "complicated" : true });
            frame.settle(true);
            if (isShown(frame.index) && !isGoing) tells("onState", false, false, frame.isBad);
        }
        // A page may keep its browser at work for good, in spite of all its limits. Each is asked for a sign of life; one that gives none for
        // some seconds, while this page's own time runs, goes with its frame and all the others, as they may have a thread together. It is not
        // asked for again in this book, and what was read is shown anew.
        let beaten = 0;
        notes.beat();
        root.document.addEventListener("visibilitychange", onHidden);
        const beat = root.setInterval(() => {
            const time = Date.now(), isLate = time - beaten > BEAT * 1.8;
            beaten = time;
            notes.beat();
            let stuck = null;
            frames.forEach((frame) => {
                if (!frame.isReady || !frame.port) return;
                if (isLate || root.document.hidden) frame.silent = 0; else frame.silent += 1;
                ask(frame);
                if (frame.isNoted && (frame.silent > 2 || isUndrawn(frame))) silent.add(frame.note);
                // of those that are silent it is the one that said last that it goes to work: they have a thread together
                if (frame.silent > MOST_SILENT && (!stuck || frame.began > stuck.began)) stuck = frame;
            });
            if (stuck && !isMending) mend(stuck);
        }, BEAT);
        let isMending = false;
        async function mend(frame) {
            const { index } = frame;
            isMending = true;
            console.warn("m-book-reader: a page gave no sign of life and was closed", items[index].path);
            items[index].isStuck = true;
            // its note stays: it is not opened by itself the next time either
            if (!frame.isNoted) notes.add(frame.note, book, index);
            frame.isNoted = false;
            noted.delete(frame.note);
            const place = vm.place, wasShown = isShown(index), had = root.document.activeElement === holder;
            // whoever waits for one of them goes on
            going += 1;
            Array.from(frames.keys()).forEach(drop);
            control.onmessage = null;
            control.close();
            const iframe = await vm.reframe();
            isMending = false;
            if (isOver || !iframe) return;
            connect(iframe);
            if (had) holder.focus();
            const [first] = units[now];
            if (wasShown || !place || place.spineIndex !== first.index) show(first.index, { edge: "start" }, "layout");
            else show(first.index, { cfi: place.cfi }, "layout");
        }
        let isHeld = false;
        const hold = () => { if (holder && root.document.activeElement === holder && !(frames.get(units[now][0].index) || {}).port) { isHeld = true; vm.$el.focus({ preventScroll: true }); } };
        const titleOf = (index) => { const line = lineAt(vm.contents, index, []); return [vm.bookTitle, line && line.label].filter(Boolean).join(", ").slice(0, 300) || L("Book##Media"); };
        function drop(index) {
            const frame = frames.get(index);
            if (!frame) return;
            frames.delete(index);
            if (!frame.port) return;
            unnote(frame);
            frame.port.onmessage = null;
            frame.port.close();
            for (let n = queue.length - 1; n >= 0; n--) if (queue[n].frame === frame) queue.splice(n, 1);
            frame.settle(false);
            frame.arrive();
            control.postMessage({ t: "close", id: frame.id });
        }
        const num = (value, low, high) => clamp(Number(value) || 0, low, high);
        const text = (value, most) => (typeof value === "string" ? value.slice(0, most) : "");
        const rectOf = (frame, rect) => {
            const box = frame.box || { x: 0, y: 0, scale: 1 }, along = (value, from) => from + num(value, -1e5, 1e5) * (box.scale || 1);
            return rect ? { left: along(rect.left, box.x), right: along(rect.right, box.x), top: along(rect.top, box.y), bottom: along(rect.bottom, box.y) } : null;
        };
        async function heard(frame, data) {
            const { index } = frame;
            if (data.t === "ready") {
                frame.isReady = true;
                await sendFonts(frame);
                const found = await frame.text;
                frame.text = null;
                if (frames.get(index) !== frame) return;
                if (!found || found.text === undefined) { frame.port.postMessage({ t: "none" }); spoil(frame, !!found && found.isOver); return; }
                const item = items[index];
                const ids = vm.contents.concat(vm.pages).filter((line) => line.spineIndex === index && line.fragment).map((line) => line.fragment).slice(0, 3000);
                note(frame);
                // the browser has the note once what this page does now is done
                await wait(0);
                if (frames.get(index) !== frame) return;
                frame.port.postMessage({ t: "show", page: { text: found.text, isDrawing: String(found.contentType).startsWith("image/svg+xml"), isFixed: item.isFixed, size: item.isFixed && pkg.viewportWidth ? { width: pkg.viewportWidth, height: pkg.viewportHeight } : null, path: item.path, base: item.base, language: pkg.language || "", isRtl: pkg.direction === "rtl", ids },
                    isAhead: !isShown(index), view: tellFrame(frame, "view", true), at: frame.at, marks: { note: tellFrame(frame, "note", true), find: tellFrame(frame, "find", true) } });
            } else if (data.t === "need") {
                const found = await need(frame, text(data.path, 2000), ["page", "style"].includes(data.what) ? data.what : "part", data.isLater);
                if (frames.get(index) !== frame) return;
                const message = Object.assign({ t: "member", id: data.id }, found);
                if (found && found.bytes && !kept.has(data.path)) frame.port.postMessage(message, [found.bytes]); else frame.port.postMessage(message);
            } else if (data.t === "size") { frame.size = { width: num(data.width, 1, 20000), height: num(data.height, 1, 20000) }; placeFrames(); }
            else if (data.t === "alive") { if (data.n >= frame.began && !isUndrawn(frame)) silent.delete(frame.note); if (data.n >= frame.until) unnote(frame); }
            else if (data.t === "work") frame.began = ++order;
            else if (data.t === "drawn") { frame.isDrawn = true; frame.seenAt = 0; unnote(frame); }
            else if (data.t === "waiting") unnote(frame);
            else if (data.t === "laid") { if (!isShown(index)) frame.until = ++order; frame.isLaid = true; ask(frame); frame.ms = data.ms; Object.keys(given).forEach((name) => tellFrame(frame, name)); frame.settle(true); }
            else if (data.t === "failed") { console.warn("m-book-reader: a page was not shown", items[index].path, text(data.why, 200)); unnote(frame); spoil(frame, data.why === "complicated"); }
            else if (data.t === "place") placed(frame, data);
            // what the person does counts only in what is shown
            else if (data.t === "edge" && isGoing && (frame.isSeen || isShown(index))) { waiting = data.by > 0 ? 1 : -1; return; }
            else if (!isShown(index)) return;
            else if (data.t === "edge") turn(data.by > 0 ? 1 : -1, true);
            else if (data.t === "link") goPlace({ path: text(data.path, 2000), fragment: text(data.fragment, 1000) });
            else if (data.t === "note") tells("onNote", { text: text(data.text, 4000), path: text(data.path, 2000), fragment: text(data.fragment, 1000) });
            else if (data.t === "out") tells("onOut", text(data.href, 4000));
            else if (data.t === "select") tells("onSelect", data.cfi ? { cfi: text(data.cfi, 4000), text: text(data.text, 20000), rect: rectOf(frame, data.rect), frame } : null);
            else if (data.t === "mark") tells("onMark", text(data.id, 200), rectOf(frame, data.rect));
            else if (data.t === "tap") tells("onTap", ((frame.box ? frame.box.x : 0) + num(data.x, 0, 1) * (frame.box ? frame.box.width : stage.width)) / (stage.width || 1), !!data.isTouch);
            else if (data.t === "key") tells("onKey", { key: text(data.key, 20), ctrlKey: !!data.ctrlKey, shiftKey: !!data.shiftKey, isFrame: true });
        }
        const placed = (frame, data) => {
            frame.isLost = !!data.isLost;
            frame.arrive();
            if (frame.isLost) return;
            const was = frame.place;
            frame.place = { cfi: text(data.cfi, 4000), until: text(data.until, 4000), text: text(data.text, 200), screen: num(data.screen, 0, 1e6), screens: num(data.screens, 1, 1e6), share: num(data.share, 0, 1), isWhole: !!data.isWhole, ids: (Array.isArray(data.ids) ? data.ids : []).slice(0, 200).map((id) => text(id, 1000)), how: text(data.how, 20) };
            // a page that is ready beside the one that is read
            if (!isShown(frame.index) || !frame.isSeen || frame.isGoing) return;
            // where the layout changed only
            if (data.reason === "layout" && was && was.screens === frame.place.screens && was.screen === frame.place.screen) return;
            tell(["turn", "go"].includes(data.reason) ? data.reason : "layout");
        };
        // The place of what is shown, told to the component: the first page of two is it
        const tell = (reason) => {
            const unit = units[now] || [], frame = frames.get(unit.length ? unit[0].index : -1);
            if (!frame || !frame.place) return;
            const { index } = frame, last = frames.get(unit[unit.length - 1].index) || frame;
            const { ids, share, isWhole } = frame.place;
            // by the last page of the text, whatever stands beside it
            const isEnd = isWhole && unit.some((one) => one.index === lastLinear);
            tells("onPlace", { cfi: frame.place.cfi, until: (last.place || frame.place).until, text: frame.place.text, memberPath: items[index].path, spineIndex: index, ids, screen: frame.place.screen, screens: frame.place.screens,
                fraction: isEnd ? 1 : Math.min(0.9999, (weights[index] + (counts(items[index]) ? items[index].size * share : 0)) / whole), isEnd, isFixed: items[index].isFixed, structureTag: pkg.structureTag, how: frame.place.how }, reason);
        };
        function placeFrames() {
            if (!control || !stage.width || !stage.height) return;
            const list = [];
            frames.forEach((frame) => {
                const unit = units.find((one) => one.some((some) => some.index === frame.index)) || [{ index: frame.index, side: "center" }];
                const side = unit.find((one) => one.index === frame.index).side;
                let box = { x: 0, y: 0, width: stage.width, height: stage.height, scale: 1 };
                if (items[frame.index].isFixed || frame.size) {
                    const size = frame.size || { width: pkg.viewportWidth || 1000, height: pkg.viewportHeight || 1400 };
                    const room = side === "center" ? stage.width : stage.width / 2;
                    const scale = Math.min(room / size.width, stage.height / size.height);
                    const width = size.width * scale, height = size.height * scale;
                    box = { x: side === "center" ? (stage.width - width) / 2 : side === "left" ? room - width : room, y: (stage.height - height) / 2, width: size.width, height: size.height, scale };
                }
                frame.box = Object.assign({}, box, { width: box.width * box.scale });
                list.push(Object.assign({ id: frame.id, isShown: isShown(frame.index) && !!frame.isSeen, title: titleOf(frame.index) }, box));
            });
            control.postMessage({ t: "place", list });
        }
        let fonts = null;
        // The reader's own font, as bytes: the frame can load nothing itself
        async function sendFonts(frame) {
            if (vm.setup.family !== "sans" || frame.hasFonts) return;
            frame.hasFonts = true;
            fonts = fonts || Promise.all([["latin-wght-normal", "normal", LATIN], ["latin-wght-italic", "italic", LATIN], ["latin-ext-wght-normal", "normal", LATIN_MORE], ["latin-ext-wght-italic", "italic", LATIN_MORE]].map(async ([file, style, range]) => {
                const answer = await root.fetch(versioned(FACE + file + ".woff2"));
                return answer.ok ? { family: "m-book-sans", style, range, bytes: await answer.arrayBuffer() } : null;
            })).catch(() => []);
            const list = (await fonts).filter(Boolean);
            if (frames.get(frame.index) === frame) frame.port.postMessage({ t: "fonts", list });
        }

        // ---- going from place to place ----

        // A turn that is asked for while a page is laid out: it waits, and the last of them is the one
        let isGoing = false, waiting = 0;
        const goOn = () => { const by = waiting; isGoing = false; waiting = 0; if (by) turn(by); };
        const unitOf = (index) => units.findIndex((unit) => unit.some((one) => one.index === index));
        // Show a page of the spine at a place; answers whether the place was found, and null when the person went elsewhere before it was
        async function show(index, at, reason) {
            if (isOver) return null;
            const mine = ++going;
            isGoing = true;
            waiting = 0;
            // one beside the text, which a link leads to, has a turn of its own right after what was read, until it is left
            const isBeside = units[now] && units[now].isBeside;
            if (isBeside && !units[now].some((one) => one.index === index)) { units.splice(now, 1); now -= 1; }
            let unit = unitOf(index);
            if (unit < 0) { units.splice(Math.max(0, now) + 1, 0, Object.assign([{ index, side: "center" }], { isBeside: true })); unit = unitOf(index); }
            const list = units[unit].map((one) => ensure(one.index, one.index === index ? at : undefined));
            list.forEach((frame) => { if (frame.port && !frame.wasSeen) { if (frame.isReady) note(frame); frame.port.postMessage({ t: "now" }); } });
            now = unit;
            tells("onState", true);
            pump();
            const isLate = root.setTimeout(() => { if (mine === going) tells("onState", true, true); }, 250);
            await Promise.all(list.map((frame) => frame.laid));
            root.clearTimeout(isLate);
            if (mine !== going || isOver) return null;
            const main = frames.get(index);
            // it went elsewhere while it was laid out, and was closed
            if (!main) { tells("onState", false, false, true); hold(); goOn(); return true; }
            // one that is there already, or was laid out ahead at another place
            if (!main.isBad && (main.wasSeen || !isSame(main.at, at))) {
                main.at = at;
                main.placed = new Promise((resolve) => { main.arrive = resolve; });
                main.isGoing = true;
                main.port.postMessage({ t: "go", at, reason: reason === "layout" || reason === "open" ? "layout" : "go" });
            }
            if (!main.isBad) await Promise.race([main.placed, wait(2000)]);
            main.isGoing = false;
            if (mine !== going || isOver) return null;
            list.forEach((frame) => { frame.isSeen = frame.wasSeen = true; });
            Array.from(frames.keys()).forEach((one) => { if (!isShown(one)) { const frame = frames.get(one); frame.isSeen = false; if (!beside().includes(one)) drop(one); } });
            placeFrames();
            // what is drawn for the first time may stop the browser too
            list.forEach((frame) => { if (frame.port && !frame.isBad && !frame.isDrawn && !root.document.hidden) see(frame); });
            frames.forEach((frame) => { if (frame.port && !isShown(frame.index)) unsee(frame); });
            // the keys go on in the page that is there now
            if (isHeld && root.document.activeElement === vm.$el) holder.focus();
            isHeld = false;
            if (holder && root.document.activeElement === holder) { if (main.port) control.postMessage({ t: "focus", id: main.id }); else hold(); }
            tells("onState", false, false, main.isBad || false);
            if (main.isLost) { goOn(); return false; }
            tell(reason);
            root.clearTimeout(ahead);
            ahead = root.setTimeout(prepare, 120);
            goOn();
            return true;
        }
        const isSame = (a, b) => JSON.stringify(a || {}) === JSON.stringify(b || {});
        let ahead = 0;
        const beside = () => (units[now + 1] || []).map((one) => one.index);
        // the next one is laid out while this one is read
        const prepare = () => { if (!isOver) beside().forEach((index) => { if (items[index].path) ensure(index, { edge: "start" }); }); };
        const remember = () => { const place = vm.place; if (place) { history.push({ cfi: place.cfi, index: place.spineIndex }); if (history.length > 50) history.shift(); } tells("onHistory", history.length > 0); };

        function turn(by, isEdge) {
            if (now < 0) return;
            if (isGoing) { waiting = by; return; }
            const unit = units[now], frame = unit && frames.get(unit[0].index);
            if (!isEdge && frame && frame.isLaid && !frame.isBad && !items[frame.index].isFixed) { frame.port.postMessage({ t: "turn", by, reason: "button" }); return; }
            const next = units[now + by];
            if (!next) { if (by > 0) tells("onEnd"); return; }
            show(next[0].index, { edge: by > 0 ? "start" : "end" }, "turn");
        }
        const goCfi = (cfi, reason, more) => { const index = indexOf(cfi); return index < 0 || !items[index].path ? Promise.resolve(false) : show(index, Object.assign({ cfi }, more), reason || "go"); };
        function goPlace(to) {
            if (to.cfi) { remember(); return goCfi(to.cfi, "go"); }
            const index = to.path !== undefined ? items.findIndex((item) => item.path === to.path) : to.spineIndex;
            if (!(index >= 0) || !items[index] || !items[index].path) return Promise.resolve(false);
            remember();
            return show(index, to.fragment ? { fragment: to.fragment } : { edge: "start" }, "go");
        }
        const goShare = (share, reason) => {
            const wanted = clamp(share, 0, 1) * whole, linear = items.filter((item) => item.isLinear);
            const item = linear.find((one) => wanted < weights[one.index] + one.size) || linear[linear.length - 1];
            return show(item.index, { share: (wanted - weights[item.index]) / item.size }, reason || "go");
        };
        async function back() {
            const last = history.pop();
            tells("onHistory", history.length > 0);
            if (last) await goCfi(last.cfi, "go");
        }

        // ---- opening ----

        const plan = () => {
            const wide = stage.width > stage.height;
            isPair = pkg.spread !== "none" && vm.setup.columns !== 1 && (vm.setup.columns === 2 || pkg.spread === "both" || wide);
            const linear = items.filter((item) => item.isLinear);
            units = spreadsOf(linear.length ? linear : items.filter((item) => item.path), pkg.direction === "rtl", isPair);
        };
        // Where the person was, in a book that is as it was; else by the text there, in its page and then in the whole book
        async function goTo(position, reason) {
            const start = units[0][0].index;
            if (!position || (!position.cfi && !(position.fraction > 0))) { return await show(start, { edge: "start" }, "layout") === null ? "" : "start"; }
            const isChanged = !!position.structureTag && !!pkg.structureTag && position.structureTag !== pkg.structureTag;
            const byPath = isChanged && position.memberPath ? items.findIndex((item) => item.path === position.memberPath) : -1;
            const index = byPath >= 0 ? byPath : position.cfi ? indexOf(position.cfi) : -1;
            if (index >= 0 && items[index].path) {
                const isFound = await show(index, { cfi: position.cfi, text: position.text, isChanged }, reason);
                // the person is where they went meanwhile
                if (isFound === null) return "";
                if (isFound && (!isChanged || position.text)) return isChanged ? "text" : "same";
            }
            if (position.text && vm.searchBook) {
                const mine = going;
                try {
                    const found = await answerOf(() => vm.searchBook({ query: position.text.slice(0, 60).replace(/\s+\S*$/, ""), limit: 1, signal: signal.signal }));
                    if (mine !== going || isOver) return "";
                    const isFound = found && found.matchList && found.matchList.length ? await goCfi(found.matchList[0].cfi, reason) : false;
                    if (isFound === null) return "";
                    if (isFound) return "text";
                } catch (err) { console.info("m-book-reader: the place was not looked for", err); }
            }
            // a guess is no place that the person chose: what they had stays kept until they move
            return await goShare(position.fraction || 0, "layout") === null ? "" : "share";
        }
        async function open(given, iframe, size, position) {
            if (!vm.loadMember) throw new Error("loadMember is needed for an EPUB");
            pkg = given;
            stage = size;
            items = (pkg.spineList || []).map((item, index) => ({ index, path: item.path, base: "epubcfi(" + String(item.cfi || "/6/" + (index + 1) * 2).replace(/^epubcfi\((.*)\)$/, "$1") + ")", size: Math.max(1, Number(item.size) || 1),
                isLinear: item.linear !== false && !!item.path, isFixed: (item.layout || pkg.layout) === "fixed", pageSpread: item.pageSpread }));
            if (!items.some((item) => item.path)) throw new Error("no pages");
            items.forEach((item) => { try { const [first] = root.Foliate.parse(item.base); bySpine.set(first[first.length - 1].index, item.index); } catch (err) { /* a place there is not found */ } });
            if (!items.some((item) => item.isLinear)) counts = (item) => !!item.path;
            let sum = 0;
            weights = items.map((item) => { const before = sum; if (counts(item)) sum += item.size; return before; });
            whole = sum || 1;
            items.forEach((item) => { if (counts(item)) lastLinear = item.index; });
            plan();
            book = String(pkg.structureTag || "").slice(0, 200) || "-";
            const ended = await notes.ended(book);
            if (isOver) return "";
            items.forEach((item) => { item.ended = ended.get(item.index) || null; });
            connect(iframe);
            return goTo(position, "open");
        }
        function connect(iframe) {
            const channel = new root.MessageChannel();
            holder = iframe;
            control = channel.port1;
            control.onmessage = ({ data }) => { if (data && data.t === "left") frames.forEach((frame, index) => { if (frame.id === data.id) { console.warn("m-book-reader: a page went elsewhere and was closed"); lose(index); } }); };
            holder.contentWindow.postMessage({ t: "book" }, root.location.origin, [channel.port2]);
        }
        const each = (run) => frames.forEach((frame, index) => { if (frame.isLaid && !frame.isBad) run(frame, index); });
        self = {
            open, turn, compare: (a, b) => root.Foliate.compare(a.cfi, b.cfi),
            isAt: (one, place) => root.Foliate.compare(one.cfi, place.cfi) >= 0 && (!place.until || root.Foliate.compare(one.cfi, place.until) < 0 || one.cfi === place.cfi),
            fieldsOf: ({ cfi, text: words, memberPath, structureTag, fraction, spineIndex, isEnd, isFixed, screen, screens }) => ({ cfi, text: words, memberPath, structureTag, fraction, spineIndex, isEnd, isFixed, screen, screens }),
            markOf: ({ cfi }) => ({ cfi }),
            goTo: (position) => { remember(); return goTo(position, "go"); }, goShare: (share) => { remember(); return goShare(share); }, goPlace, back, indexOf,
            isOwn: (path) => items.some((item) => item.path === path),
            close() {
                isOver = true;
                signal.abort();
                root.clearTimeout(ahead);
                root.clearInterval(beat);
                root.document.removeEventListener("visibilitychange", onHidden);
                notes.beaten = 0;
                Array.from(frames.keys()).forEach(drop);
                if (control) { control.onmessage = null; control.close(); }
                kept.clear();
                queue.length = 0;
                holder = null;
                pkg = null;
            },
            resize(size) {
                stage = size;
                if (!pkg) return;
                const was = isPair, index = units[now] && units[now][0].index;
                // the text that a page beside it is read from
                const before = units[now] && units[now].isBeside && units[now - 1] ? units[now - 1][0].index : -1;
                plan();
                const text = unitOf(before);
                now = index === undefined ? -1 : unitOf(index);
                // one beside the text keeps its place among the others
                if (index !== undefined && now < 0) { now = text < 0 ? units.filter((unit) => unit[0].index < index).length : text + 1; units.splice(now, 0, Object.assign([{ index, side: "center" }], { isBeside: true })); }
                if (was !== isPair && index !== undefined && items[index].isFixed) show(index, { edge: "start" }, "layout"); else placeFrames();
            },
            // the chapter that a page ended at, as the person asks for it all the same
            showEnded() {
                const { index } = units[now][0], { at } = frames.get(index) || {};
                notes.drop(items[index].ended || []);
                items[index].ended = null;
                drop(index);
                return show(index, at || { edge: "start" }, "layout");
            },
            applyView() { each((frame) => tellFrame(frame, "view")); },
            applyMarks() { each((frame) => tellFrame(frame, "note")); },
            applyFinds() { each((frame) => tellFrame(frame, "find")); },
            unselect() { each((frame) => frame.port.postMessage({ t: "unselect" })); },
            focus() {
                const frame = units[now] && frames.get(units[now][0].index);
                if (!frame || !holder || !holder.contentWindow) return;
                holder.focus();
                control.postMessage({ t: "focus", id: frame.id });
            },
            // for a measure and a test: how many frames there are, and the time of the last layout
            state: () => ({ frames: frames.size, running, waiting: queue.length, ms: Array.from(frames.values(), (frame) => frame.ms), kept: keptBytes, units: units.length })
        };
        return self;
    }
    reader.engines = { epub };
    // what the engine in the other file takes from here
    reader.parts = { L, clamp, wait, versioned, statusOf, listened, bytesOf, notes, silent, LOAD, STILL, BEAT, MOST_SILENT, MARKS, NOTED: noted };
    const FILES = { pdf: "/js/WebrootPdfReader.js" };
    reader.engineOf = async (format) => { if (!reader.engines[format] && FILES[format]) await moqui.loadScript(FILES[format], null, () => !!reader.engines[format]); return reader.engines[format] || null; };

    // ---- the component ----

    // of a mark that the page has and its server has not
    const unsent = (one) => (one.isUnsent ? h("div", { class: "m-book-under", "data-book-unsent": "" }, L("Not saved yet")) : null);
    const TABS = [["contents", "Contents"], ["bookmarks", "Bookmarks"], ["notes", "Notes"], ["search", "Search"]];
    // The address that is shown and then opened, which are one: of the web and in full, or none. What a browser would complete by the page
    // it is on (https:qapps/logout) is so an address of another site.
    const outside = (href) => { try { const url = new root.URL(String(href)); return url.protocol === "https:" || url.protocol === "http:" ? url.href : ""; } catch (err) { return ""; } };
    const countText = (count, isMore) => (isMore ? L("{count} places so far", { count }) : count === 1 ? L("One place##Search") : L("{count} places", { count }));
    const inField = (el) => !!el && !!el.closest && !!el.closest("input, textarea, select, [contenteditable='true'], .q-menu, .q-slider, [role=tab]");

    const Reader = {
        name: "mBookReader",
        props: {
            format: { type: String, default: "epub" },
            // an EPUB needs the first two, a PDF the second alone
            loadPackage: Function, loadMember: Function, searchBook: Function,
            // changes when another book is to be shown
            sourceKey: [String, Number],
            position: Object, highlights: { type: Array, default: () => [] }, bookmarks: { type: Array, default: () => [] }, settings: Object,
            title: String, height: String, isReadOnly: Boolean, isClosable: Boolean
        },
        emits: ["ready", "position", "update:settings", "highlight", "highlight-change", "highlight-remove", "note-draft", "bookmark", "bookmark-remove", "error", "close"],
        data() {
            return { phase: "waiting", problem: "", isWaiting: false, isBad: false, bookTitle: "", contents: [], pages: [], landmarks: [], place: null, canGoBack: false,
                panel: "", isSetting: false, isSilent: false, isBare: false, isNarrow: false, isFull: false, isRtlBook: false, stage: { width: 0, height: 0 },
                selection: null, mark: null, was: null, noteText: "", keptNote: "", noteKey: "", noteProblem: "", isSaving: false, isNoting: false, footnote: null, outside: "", notice: null, said: "", sliding: null,
                isSignedOut: false, query: "", asked: "", finds: [], found: null, after: null, unread: 0, isSearching: false, searchProblem: "", pageLabel: "", frameKey: 0,
                canCopy: true, isLocked: false, isWrong: false, password: "", isOffline: false, progress: null };
        },
        computed: {
            isPdf() { return this.format === "pdf"; },
            // a PDF has its search in itself
            canSearch() { return this.isPdf || !!this.searchBook; },
            setup() { return Object.assign({}, this.isPdf ? reader.PDF_SETTINGS : reader.SETTINGS, this.settings); },
            theme() { return this.setup.theme === "auto" ? (this.$q && this.$q.dark && this.$q.dark.isActive ? "dark" : "light") : this.setup.theme; },
            line() { return this.place ? lineAt(this.contents, this.place.spineIndex, this.place.ids, this.place.upper) : null; },
            printed() { return this.isPdf ? this.place && { label: this.place.label } : this.place && this.pages.length ? lineAt(this.pages, this.place.spineIndex, this.place.ids) : null; },
            bookmarked() {
                const { place } = this;
                if (!place || !this.engine) return [];
                return this.bookmarks.filter((one) => { try { return this.engine.isAt(one, place); } catch (err) { return false; } });
            }
        },
        watch: {
            sourceKey() { this.start(); },
            highlights: { deep: true, handler() { if (this.engine) this.engine.applyMarks(); } },
            theme() { if (this.engine) this.engine.applyView(); },
            settings: { deep: true, handler() { this.applySettings(); } }
        },
        mounted() {
            this.sized = new root.ResizeObserver(() => this.measure());
            this.sized.observe(this.$refs.stage);
            this.onFull = () => { if (!root.document.fullscreenElement && this.isFull) this.isFull = false; };
            root.document.addEventListener("fullscreenchange", this.onFull);
            this.start();
        },
        beforeUnmount() {
            this.stop();
            this.sized.disconnect();
            root.clearTimeout(this.resizing);
            root.clearTimeout(this.baring);
            root.document.removeEventListener("fullscreenchange", this.onFull);
            if (this.isFull && root.document.fullscreenElement) root.document.exitFullscreen().catch(() => {});
        },
        methods: {
            // ---- opening and closing ----
            stop() {
                if (this.engine) this.engine.close();
                this.engine = null;
                if (this.asking) this.asking.abort();
                Object.assign(this, { selection: null, mark: null, isNoting: false, isSaving: false, noteText: "", noteKey: "", noteProblem: "", footnote: null, outside: "", notice: null, finds: [], found: null, after: null, asked: "", place: null, canGoBack: false, searchProblem: "", canCopy: true, isLocked: false, isWrong: false, password: "", isOffline: false, progress: null });
            },
            async start(position) {
                this.stop();
                const mine = this.turn = (this.turn || 0) + 1;
                Object.assign(this, { phase: "waiting", problem: "", isWaiting: true, isBad: false, isSignedOut: false });
                this.frameKey += 1;
                let pkg = null, make = null;
                try { make = await reader.engineOf(this.format); } catch (err) { console.warn("m-book-reader", err); }
                if (mine !== this.turn) return;
                if (!make) { this.fail(L("This kind of book cannot be shown here."), "unsupported"); return; }
                // what a PDF says of itself is in the file
                if (this.isPdf && !this.loadPackage) pkg = {};
                else for (let tries = 1; tries <= TRIES; tries++) {
                    pkg = await answerOf(() => this.loadPackage());
                    if (mine !== this.turn) return;
                    if (!pkg || pkg.reasonCode !== "busy") break;
                    await wait(300 * 2 ** tries);
                    if (mine !== this.turn) return;
                }
                if (!pkg || pkg.reasonCode || !(this.isPdf || (pkg.spineList || []).length)) { const why = (pkg && pkg.reasonCode) || "failed"; this.fail((pkg && pkg.message) || (why === "signedOut" ? L(SIGNED_OUT) : L("The book could not be read.")), why); return; }
                Object.assign(this, { bookTitle: String(this.title || pkg.title || "").slice(0, 300), contents: linesOf(pkg.contentsList), pages: linesOf(pkg.pageList), landmarks: linesOf(pkg.landmarkList).filter((one) => one.spineIndex !== null), isRtlBook: pkg.direction === "rtl" });
                await this.framed;
                if (mine !== this.turn) return;
                this.measure(true);
                const engine = this.engine = root.Vue.markRaw(make(this));
                let how = "";
                try { how = await engine.open(pkg, this.$refs.frame, this.stage, position || this.position); } catch (err) {
                    if (mine === this.turn) { console.warn("m-book-reader: the book was not opened", err); this.fail(err.said || (err.why === "signedOut" ? L(SIGNED_OUT) : L("The book could not be shown.")), err.why || "failed"); }
                    return;
                }
                if (mine !== this.turn) return;
                Object.assign(this, { phase: "open", isWaiting: false });
                const given = position || this.position;
                this.tellHow(how, given);
                if (this.isNarrow) this.bare(false, true);
                this.$emit("ready", { title: this.bookTitle, how, structureTag: engine.structureTag ? engine.structureTag() : pkg.structureTag });
                // the keys turn the pages at once, unless the person is somewhere else by now
                const at = root.document.activeElement;
                if (!this.panel && !this.isSetting && (!at || at === root.document.body || this.$el.contains(at))) engine.focus();
            },
            fail(text, reasonCode) { Object.assign(this, { phase: "failed", problem: text, isWaiting: false }); this.$emit("error", { reasonCode: reasonCode || "failed", message: text }); },
            // the frame anew, for the engine: the one before does not answer
            async reframe() {
                const { engine } = this;
                this.frameKey += 1;
                await this.$nextTick();
                await this.framed;
                return this.engine === engine ? this.$refs.frame : null;
            },
            onFrame() { if (this.frameLoaded) this.frameLoaded(); },
            measure(isNow) {
                const { stage } = this.$refs;
                if (!stage) return;
                this.isNarrow = this.$el.clientWidth < 600;
                const size = { width: Math.floor(stage.clientWidth), height: Math.floor(stage.clientHeight) };
                if (size.width === this.stage.width && size.height === this.stage.height) return;
                this.stage = size;
                root.clearTimeout(this.resizing);
                if (this.engine && !isNow) this.resizing = root.setTimeout(() => { if (this.engine) { if (!this.isNoting) this.selection = this.mark = null; this.engine.resize(this.stage); } }, 80);
            },
            viewOf() {
                const { setup } = this;
                if (this.isPdf) return { isPaged: setup.flow === "paged", columns: clamp(Number(setup.columns) || 0, 0, 2), fit: ["width", "page", "zoom"].includes(setup.fit) ? setup.fit : "width", zoom: clamp(Number(setup.zoom) || 100, 25, 500),
                    paper: this.theme === "dark" && ["dim", "invert"].includes(setup.paper) ? setup.paper : "plain", isMoving: !root.matchMedia("(prefers-reduced-motion: reduce)").matches, colors: Object.assign(colorsOf(this.theme), { marks: colorsOf(this.theme === "dark" && setup.paper === "invert" ? "dark" : "light").marks, ground: { light: "#e4e5e8", sepia: "#e6dcc6", dark: "#101113" }[this.theme] || "#e4e5e8" }) };
                return { isPaged: setup.flow !== "scrolled", columns: clamp(Number(setup.columns) || 0, 0, 2), size: clamp(Number(setup.size) || 100, 50, 300), family: setup.family, line: Number(setup.line) || 0, margin: setup.margin, isHyphenated: !!setup.isHyphenated,
                    isMoving: !root.matchMedia("(prefers-reduced-motion: reduce)").matches, colors: colorsOf(this.theme) };
            },
            set(more) { this.$emit("update:settings", Object.assign({}, this.setup, more)); this.$nextTick(() => this.applySettings()); },
            applySettings() {
                const text = JSON.stringify(this.setup);
                if (text === this.applied || !this.engine) return;
                const was = this.applied ? JSON.parse(this.applied) : {};
                this.applied = text;
                if (was.columns !== this.setup.columns) this.engine.resize(this.stage);
                this.engine.applyView();
            },

            // ---- what the engine says ----
            onState(isWaiting, isLate, isBad) { this.isWaiting = !!isWaiting && (!!isLate || this.isWaiting); this.isBad = isBad || false; },
            onPlace(place, reason) {
                const before = this.line;
                this.place = place;
                if (reason === "turn" || reason === "go") { if (!this.isWriting()) this.selection = this.mark = null; if (this.notice) this.notice = null; }
                if (reason === "turn" && (this.isNarrow || this.isFull)) this.bare(true);
                // a new chapter is said, and so is each screen that the person turned to by a key or a button
                const isTurned = reason === "turn" && ["key", "button", "edge"].includes(place.how);
                this.$nextTick(() => {
                    if (this.line !== before && this.line) this.said = this.line.label + ", " + this.percent();
                    else if (isTurned && this.isPdf) this.said = this.pageText();
                    else if (isTurned) this.said = [place.screens > 1 ? L("{page} of {pages} in this chapter", { page: place.screen + 1, pages: place.screens }) : "", this.percent()].filter(Boolean).join(", ");
                });
                this.$emit("position", Object.assign(this.engine.fieldsOf(place), { chapter: this.line ? this.line.label : "", page: this.printed ? this.printed.label : "", isMoved: reason === "turn" || reason === "go" }));
            },
            onHistory(canGoBack) { this.canGoBack = canGoBack; },
            // what is on the page can be read on; the next is not there
            onSignedOut() { this.isSignedOut = true; if (this.phase === "open") this.notice = { text: L(SIGNED_OUT) }; },
            // a pinch or the wheel; 0 is the width again
            onZoom(zoom) { this.set(zoom ? { fit: "zoom", zoom } : { fit: "width" }); },
            onNoCopy() { this.said = L("This file does not allow its text to be copied."); this.notice = { text: this.said }; },
            askPassword(isWrong) { Object.assign(this, { isLocked: true, isWrong, password: "" }); this.said = isWrong ? L("That password does not open the file.") : ""; this.$nextTick(() => { const el = this.$refs.lock && this.$refs.lock.querySelector("input"); if (el) el.focus(); }); },
            givePassword() { const { password } = this; if (!password || !this.engine) return; Object.assign(this, { isLocked: false, password: "" }); this.engine.givePassword(password); },
            pageText() { const { place } = this; return !place || !place.count ? "" : place.label === String(place.pageNumber) ? L("Page {page} of {pages}", { page: place.pageNumber, pages: place.count }) : L("Page {label} ({page} of {pages})", { label: place.label, page: place.pageNumber, pages: place.count }); },
            onEnd() { this.said = L("This is the end of the book."); },
            // the file is another by now: the book is opened anew, at the same place if that is still there
            onChanged() { if (this.isReopening) return; this.isReopening = true; const { place } = this; root.setTimeout(() => { this.isReopening = false; if (this.$el && this.$el.isConnected) this.start(place || undefined); }, 0); },
            // Whether the note that is open has something typed, which goes only when it is saved or left
            isWriting() { return this.isNoting && !!(this.selection || this.mark) && this.noteText.trim() !== this.keptNote; },
            onSelect(selection) { if (this.isWriting()) return; this.isNoting = false; this.mark = null; this.selection = selection; },
            onMark(id, rect) { if (this.isWriting()) return; const one = this.highlights.find((some) => String(some.id) === id); if (one) Object.assign(this, { selection: null, mark: { id: one.id, text: one.text, color: one.color, rect }, was: { color: one.color, note: (one.note || "").trim() }, noteText: one.note || "", keptNote: one.isUnsent ? "" : (one.note || "").trim(), isNoting: !!one.note, noteKey: String(one.id), isSaving: false, noteProblem: one.isUnsent ? L("This note is not saved yet.") : "" }); },
            onNote(note) { this.footnote = note; this.$nextTick(() => { if (this.$refs.footnote) this.$refs.footnote.focus(); }); },
            onOut(href) {
                href = outside(href);
                if (!href) return;
                // the shell shows a guarded account all of the address itself, and may open none
                if (moqui.config && moqui.config.guardedAccount && moqui.askOutside) moqui.askOutside(href, () => this.openOut(href));
                else this.outside = href;
            },
            openOut(href) {
                this.outside = "";
                const link = root.document.createElement("a");
                Object.assign(link, { href, target: "_blank", rel: "noopener noreferrer" });
                link.click();
            },
            onTap(share, isTouch) {
                // a click in a frame is not seen by the menu
                if (this.isSetting) { this.isSetting = false; return; }
                if (this.isWriting()) return;
                if (this.selection || this.mark || this.footnote) { this.selection = this.mark = this.footnote = null; return; }
                // a mouse has the buttons and the wheel: its click only brings the tools of the full screen, or takes them away
                if (!isTouch) { if (this.isFull || this.isNarrow) this.bare(!this.isBare); return; }
                if (share < 0.28) this.step(this.isRtlBook ? 1 : -1);
                else if (share > 0.72) this.step(this.isRtlBook ? -1 : 1);
                else this.bare(!this.isBare);
            },
            // the tools over the text, on a phone and in full screen: away or there, and with isBrief there for a moment
            bare(isBare, isBrief) {
                root.clearTimeout(this.baring);
                this.isBare = isBare;
                if (!isBare && isBrief) this.baring = root.setTimeout(() => { if (!this.panel && !this.isSetting && !this.$el.querySelector(".m-book-bar :focus, .m-book-foot-tools :focus, .m-book-bar [aria-expanded=true]")) this.isBare = true; }, 3000);
            },
            step(by) { if (this.engine) this.engine.turn(by); },
            visit(to) { if (!this.engine) return; if (this.isNarrow) this.panel = ""; this.notice = null; this.engine.goPlace(to).then(() => { if (!this.panel && this.engine) this.engine.focus(); }); },

            // For the page: to a position of the event of that name, in the book that is open. Answers "same", "text" or "share", as ready says it
            async goTo(position) {
                const { engine } = this;
                if (!engine || !position) return "";
                const how = await engine.goTo(position);
                if (this.engine === engine) this.tellHow(how, position);
                return how;
            },
            tellHow(how, position) {
                if (how === "text") this.notice = { text: L("This book changed since you last read it. This is the place you were at.") };
                else if (how === "share" && position && (position.cfi || position.pageNumber || position.page)) {
                    this.notice = { text: L("This book changed since you last read it. You were about {percent}% through.", { percent: Math.round((position.fraction || 0) * 100) }) };
                    if (!this.isNarrow) this.panel = "contents";
                }
            },

            // ---- keys, from the frame and from here ----
            onKey({ key, ctrlKey, isFrame }) {
                const low = key.toLowerCase();
                if (low === "escape") {
                    // what somebody typed goes only when they say so
                    if (this.isWriting()) { this.said = this.noteProblem = L("Save the note, or cancel it."); return true; }
                    if (this.selection || this.mark || this.footnote) { this.selection = this.mark = this.footnote = null; this.engine.unselect(); this.engine.focus(); }
                    else if (this.panel) this.togglePanel(this.panel);
                    else if (this.isFull) this.toggleFull();
                    else if (isFrame) { this.bare(false); this.$nextTick(() => { const first = this.$refs.bar && this.$refs.bar.querySelector("button"); if (first) first.focus(); }); }
                    else return false;
                } else if (ctrlKey && low === "home") this.visit({ spineIndex: 0 });
                else if (ctrlKey && low === "end") this.engine.goShare(1);
                else if ((low === "f" && ctrlKey) || (key === "/" && !ctrlKey)) { if (!this.canSearch) return false; this.openPanel("search"); }
                else if (ctrlKey) return false;
                else if (low === "b") this.toggleBookmark();
                else if (low === "c") this.togglePanel("contents");
                else if (low === "f") this.toggleFull();
                else if (low === "s") { this.bare(false); this.$nextTick(() => { const el = this.$refs.bar && this.$refs.bar.querySelector("[data-book-settings]"); if (el) { el.focus(); el.click(); } }); }
                else if (key === "+" || key === "=" || key === "-") this.grow(key === "-" ? -10 : 10);
                else return false;
                return true;
            },
            onKeydown(event) {
                if (event.defaultPrevented || !this.engine || event.altKey) return;
                const { key } = event, ctrlKey = event.ctrlKey || event.metaKey;
                if (key === "Escape" && !event.target.closest(".q-menu, .q-dialog")) { if (this.onKey({ key, ctrlKey })) event.preventDefault(), event.stopPropagation(); return; }
                if (inField(event.target)) return;
                const onButton = !!event.target.closest("button, a, summary, [role=button]"), aside = this.isRtlBook ? -1 : 1;
                const by = ctrlKey || event.shiftKey || event.target.closest(".m-book-panel") ? 0 : { ArrowRight: aside, ArrowLeft: -aside, PageDown: 1, PageUp: -1, " ": onButton ? 0 : 1 }[key] || 0;
                if (by) { event.preventDefault(); this.step(by); return; }
                if (this.onKey({ key, ctrlKey })) { event.preventDefault(); event.stopPropagation(); }
            },
            grow(by) {
                if (this.isPdf) { const zoom = clamp(Math.round(((this.place ? this.place.percent : this.setup.zoom) + by * 1.5) / 5) * 5, 25, 500); this.set({ fit: "zoom", zoom }); this.said = L("Size {percent}%", { percent: zoom }); return; }
                this.set({ size: clamp(this.setup.size + by, 50, 300) }); this.said = L("Text size {percent}%", { percent: clamp(this.setup.size + by, 50, 300) });
            },
            toggleFull() {
                const { document } = root;
                if (this.isFull) { this.isFull = false; if (document.fullscreenElement) document.exitFullscreen().catch(() => {}); return; }
                // without the browser's, over the whole page
                this.isFull = true;
                if (document.fullscreenEnabled) document.documentElement.requestFullscreen().catch(() => {});
                this.bare(false, true);
                this.$nextTick(() => { this.measure(); if (this.engine) this.engine.focus(); });
            },

            // ---- marks, bookmarks ----
            paint(color) {
                if (this.mark) {
                    const key = this.noteKey, saving = this.saveMark(color);
                    this.mark = Object.assign({}, this.mark, { color });
                    if (saving) saving.then(null, (err) => { if (this.mark && this.noteKey === key) this.noteFailed(err); });
                    return;
                }
                // what was typed goes with the color
                if (this.isWriting()) { this.saveNote(color); return; }
                this.addMark(color, "");
                this.leaveSelection();
            },
            // Tell the page of a mark. It may give a promise of when the server has it: then this answers one, else null
            telling(tell) { const waits = []; tell((promise) => { waits.push(promise); }); return waits.length ? Promise.all(waits) : null; },
            // words over two pages of a PDF are a mark in each, the note with the first. The key is that of the note that is open, so that one that is saved again is the same one
            addMark(color, note, key) { return this.telling((until) => this.parts().forEach((one, n) => this.$emit("highlight", Object.assign(this.newMark(one, color, n ? "" : note), key ? { key: n ? key + "." + n : key } : {}), until))); },
            parts() { return ((this.selection && this.selection.parts) || [this.selection]).filter(Boolean); },
            newMark(one, color, note) { return Object.assign(this.engine.markOf(one), { text: one.text, color, note, chapter: this.line ? this.line.label : "" }); },
            // was: the mark as the person had it before them, by which the page's server knows that it was changed elsewhere since. A page that made this one a mark of its own then says its id
            saveMark(color) {
                const { mark: { id }, was } = this, note = this.noteText.trim().slice(0, 10000);
                this.was = { color, note };
                const saving = this.telling((until) => this.$emit("highlight-change", { id, color, note, was }, until));
                return saving && saving.then((answers) => { const own = answers.find((one) => one && one.id); if (own && this.mark && this.mark.id === id) this.mark = Object.assign({}, this.mark, { id: own.id }); });
            },
            noteFailed(err) { this.said = this.noteProblem = (err && err.isRefused && err.message) || L("The note is not saved. It stays here, so try again."); },
            // the field is there with its text until the page's server has the note; one that failed stays, and says so
            async saveNote(color) {
                if (this.isSaving) return;
                const note = this.noteText.trim().slice(0, 10000), key = this.noteKey, isOpen = () => this.noteKey === key && this.isNoting;
                const saving = this.mark ? this.saveMark(color || this.mark.color) : this.addMark(color || "yellow", note, key);
                if (!saving) { this.leaveSelection(); return; }
                Object.assign(this, { isSaving: true, noteProblem: "" });
                try {
                    await saving;
                    if (!isOpen()) return;
                    this.isSaving = false;
                    this.keptNote = note;
                    this.said = L("The note is saved.");
                    // more may have been typed meanwhile
                    if (!this.isWriting()) this.leaveSelection();
                } catch (err) {
                    if (!isOpen()) return;
                    this.isSaving = false;
                    this.noteFailed(err);
                }
            },
            // The page may keep what is typed until it is saved, as { id } of a mark or { key } with the place of a new one. Without a note it is left
            typeNote(text) {
                this.noteText = text;
                if (this.mark) { this.$emit("note-draft", { id: this.mark.id, color: this.mark.color, note: text, was: this.was }); return; }
                const [one] = this.parts();
                if (one && this.engine) this.$emit("note-draft", Object.assign(this.newMark(one, "yellow", text), { key: this.noteKey }));
            },
            leaveSelection() {
                if (this.isNoting) this.$emit("note-draft", this.mark ? { id: this.mark.id, note: null } : { key: this.noteKey, note: null });
                Object.assign(this, { selection: null, mark: null, was: null, isNoting: false, isSaving: false, noteText: "", noteKey: "", noteProblem: "" });
                if (this.engine) { this.engine.unselect(); this.engine.focus(); }
            },
            startNote() {
                if (!this.isNoting && !this.mark) Object.assign(this, { noteText: "", keptNote: "", noteProblem: "", noteKey: Array.from(root.crypto.getRandomValues(new Uint8Array(12)), (byte) => byte.toString(16).padStart(2, "0")).join("") });
                this.isNoting = true;
                this.$nextTick(() => { const el = this.$refs.pop && this.$refs.pop.querySelector("textarea"); if (el) el.focus(); });
            },
            copy(text) { root.navigator.clipboard.writeText(text).then(() => { this.said = L("Copied"); }, () => { this.said = L("The text was not copied. Use the keys of your browser."); }); },
            toggleBookmark() {
                if (this.isReadOnly || !this.place) return;
                if (this.bookmarked.length) { this.bookmarked.forEach((one) => this.$emit("bookmark-remove", { id: one.id })); this.said = L("The bookmark is removed"); return; }
                const { spineIndex, isEnd, isFixed, screen, screens, ...place } = this.engine.fieldsOf(this.place);
                this.$emit("bookmark", Object.assign(place, { chapter: this.line ? this.line.label : "" }));
                this.said = L("The page has a bookmark");
            },

            // ---- the panel ----
            openPanel(name) { this.panel = name; this.bare(false); this.$nextTick(() => { const el = this.$refs.panel && (this.$refs.panel.querySelector(name === "search" ? "input" : "[aria-current=true], [role=tab][aria-selected=true]")); if (el) { el.focus(); if (el.scrollIntoView && name === "contents") el.scrollIntoView({ block: "center" }); } }); },
            togglePanel(name) { if (this.panel === name) { this.panel = ""; if (this.engine) this.engine.focus(); } else this.openPanel(name); },
            async search(isMore) {
                const query = this.query.trim();
                if (!query || !this.canSearch || !this.engine) return;
                if (!isMore && query === this.asked && this.finds.length) return;
                if (this.asking) this.asking.abort();
                const mine = this.asking = new root.AbortController();
                if (!isMore) Object.assign(this, { finds: [], found: null, after: null, unread: 0, isSilent: false });
                Object.assign(this, { asked: query, isSearching: true, searchProblem: "" });
                if (this.isPdf) { await this.searchPages(query, isMore, mine); return; }
                let answer = null;
                for (let tries = 1; tries <= TRIES; tries++) {
                    answer = await answerOf(() => this.searchBook({ query, after: isMore ? this.after : undefined, limit: 50, signal: mine.signal }));
                    if (this.asking !== mine) return;
                    if (!answer || answer.reasonCode !== "busy") break;
                    await wait(300 * 2 ** tries);
                    if (this.asking !== mine) return;
                }
                this.isSearching = false;
                if (!answer || answer.reasonCode) { this.searchProblem = (answer && answer.message) || (answer && answer.reasonCode === "signedOut" ? L(SIGNED_OUT) : L("The search did not work. Try again.")); return; }
                const text = (value) => String(value || "").slice(0, 400);
                this.finds = this.finds.concat((answer.matchList || []).map((one) => ({ spineIndex: one.spineIndex, cfi: String(one.cfi), label: text(one.label), before: text(one.before), words: text(one.words), after: text(one.after) })));
                this.after = answer.after || null;
                this.unread = answer.unreadCount || 0;
                this.said = this.finds.length ? countText(this.finds.length, this.after) : L("Nothing was found");
                if (this.engine) this.engine.applyFinds();
            },
            // A PDF is looked through a page at a time, by its engine, until there are so many places more or it is at its end
            async searchPages(query, isMore, mine) {
                const most = this.finds.length + 50;
                let after = isMore ? this.after : null, silent = 0;
                do {
                    const answer = await this.engine.search({ query, after, limit: most - this.finds.length, signal: mine.signal });
                    if (this.asking !== mine) return;
                    if (answer.reasonCode) { Object.assign(this, { isSearching: false, progress: null, searchProblem: L("The search did not work. Try again.") }); return; }
                    ({ after } = answer);
                    silent += answer.silent;
                    this.finds = this.finds.concat(answer.matchList);
                    Object.assign(this, { after, unread: this.unread + answer.unreadCount + answer.silent, progress: after ? { read: answer.read, count: answer.count } : null, isSilent: silent === answer.count });
                    this.engine.applyFinds();
                } while (after && this.finds.length < most);
                Object.assign(this, { isSearching: false, progress: null });
                this.said = this.isSilent ? L("This file is of pictures and has no text to search.") : this.finds.length ? countText(this.finds.length, this.after) : L("Nothing was found");
            },
            endSearch() { Object.assign(this, { query: "", asked: "", finds: [], found: null, after: null }); if (this.engine) this.engine.applyFinds(); },
            goFind(one) { this.found = one; if (this.engine) this.engine.applyFinds(); this.visit(one); },
            goPrinted() {
                if (this.isPdf) { const to = this.engine && this.engine.pageOf(this.pageLabel.trim()); if (to) this.visit(to); else this.said = L("This book has no page {page}", { page: this.pageLabel }); return; }
                const wanted = this.pageLabel.trim().toLowerCase(), line = this.pages.find((one) => one.label.toLowerCase() === wanted);
                if (line) this.visit(line); else this.said = L("This book has no page {page}", { page: this.pageLabel });
            },
            percent() { return this.place ? Math.floor(this.place.fraction * 100) + "%" : ""; },

            // ---- drawing ----
            button(name, text, run, more) { return h(part("q-btn"), Object.assign({ flat: true, round: true, icon: "sym_o_" + name, "aria-label": text, title: text, onClick: run }, more)); },
            drawBar() {
                const has = this.bookmarked.length > 0, panel = (name, sign, text) => this.button(sign, text, () => this.togglePanel(name), { "aria-pressed": String(this.panel === name), ["data-book-" + name]: "" });
                return h("div", { ref: "bar", class: "m-book-bar", role: "toolbar", "aria-label": L("Book##Media") }, [
                    this.isClosable ? this.button("close", L("Close the book"), () => this.$emit("close"), { "data-book-close": "" }) : null,
                    panel("contents", "toc", L("Contents##Book")),
                    this.canGoBack ? this.button("undo", L("Back to where you were"), () => this.engine.back(), { "data-book-back": "" }) : null,
                    h("div", { class: "m-book-title ellipsis" }, this.bookTitle),
                    this.$slots.actions ? this.$slots.actions({ place: this.place, isDark: this.theme === "dark" }) : null,
                    this.canSearch ? panel("search", "search", L("Search in the book")) : null,
                    this.isReadOnly ? null : this.button("bookmark", has ? L("Remove the bookmark") : L("Bookmark this page"), () => this.toggleBookmark(), { "aria-pressed": String(has), class: has ? "is-on" : "", "data-book-bookmark": "" }),
                    h(part("q-btn"), { flat: true, round: true, icon: "sym_o_text_format", "aria-label": L("How the text looks"), title: L("How the text looks"), "aria-haspopup": "dialog", "data-book-settings": "" }, { default: () => h(part("q-menu"), { modelValue: this.isSetting, "onUpdate:modelValue": (isOpen) => { this.isSetting = isOpen; }, anchor: "bottom right", self: "top right" }, { default: () => this.drawSettings() }) }),
                    this.button(this.isFull ? "fullscreen_exit" : "fullscreen", this.isFull ? L("Leave full screen") : L("Full screen"), () => this.toggleFull(), { "data-book-full": "" })
                ]);
            },
            drawSettings() {
                const { setup } = this;
                const choice = (label, name, options) => h("div", { class: "m-book-choice" }, [h("div", { class: "m-book-choice-name" }, label), h("div", { role: "group", "aria-label": label, class: "m-book-options" }, options.map(([value, text]) =>
                    h("button", { type: "button", class: "m-book-option", "aria-pressed": String(setup[name] === value), ["data-book-set"]: name + ":" + value, onClick: () => this.set({ [name]: value }) }, text)))]);
                if (this.isPdf) return h("div", { class: "m-book-settings", role: "dialog", "aria-label": L("How the pages look") }, [
                    h("div", { class: "m-book-choice" }, [h("div", { class: "m-book-choice-name" }, L("Size")), h("div", { class: "m-book-size" }, [this.button("zoom_out", L("Smaller"), () => this.grow(-10), { "data-book-smaller": "" }), h("span", { "aria-live": "polite" }, (this.place ? this.place.percent : setup.zoom) + "%"), this.button("zoom_in", L("Larger"), () => this.grow(10), { "data-book-larger": "" })])]),
                    choice(L("Fit##Page"), "fit", [["width", L("Width##Fit")], ["page", L("Whole page")]]),
                    choice(L("Reading##Flow"), "flow", [["scrolled", L("Scrolling")], ["paged", L("Pages")]]),
                    this.isNarrow ? null : choice(L("Side by side"), "columns", [[0, L("Automatic")], [1, L("One page")], [2, L("Two pages")]]),
                    choice(L("Color##Look"), "theme", [["auto", L("Automatic")], ["light", L("Light")], ["dark", L("Dark")]]),
                    this.theme === "dark" ? choice(L("Pages in the dark"), "paper", [["plain", L("As they are")], ["dim", L("Dimmed")], ["invert", L("Inverted")]]) : null
                ]);
                return h("div", { class: "m-book-settings", role: "dialog", "aria-label": L("How the text looks") }, [
                    h("div", { class: "m-book-choice" }, [h("div", { class: "m-book-choice-name" }, L("Text size")), h("div", { class: "m-book-size" }, [this.button("text_decrease", L("Smaller text"), () => this.grow(-10), { "data-book-smaller": "" }), h("span", { "aria-live": "polite" }, setup.size + "%"), this.button("text_increase", L("Larger text"), () => this.grow(10), { "data-book-larger": "" })])]),
                    choice(L("Color##Look"), "theme", [["auto", L("Automatic")], ["light", L("Light")], ["sepia", L("Sepia")], ["dark", L("Dark")]]),
                    choice(L("Font"), "family", [["book", L("The book's")], ["serif", L("Serif")], ["sans", L("Easy to read")]]),
                    choice(L("Line height"), "line", [[0, L("The book's")], [1.3, L("Narrow")], [1.6, L("Medium##Spacing")], [2, L("Wide")]]),
                    choice(L("Margins"), "margin", [["narrow", L("Narrow")], ["normal", L("Medium##Spacing")], ["wide", L("Wide")]]),
                    choice(L("Reading##Flow"), "flow", [["paged", L("Pages")], ["scrolled", L("Scrolling")]]),
                    this.isNarrow ? null : choice(L("Side by side"), "columns", [[0, L("Automatic")], [1, L("One page")], [2, L("Two pages")]]),
                    choice(L("Hyphens"), "isHyphenated", [[true, L("On##Switch")], [false, L("Off")]])
                ]);
            },
            drawLine(line, isNow) { return h("li", { key: line.n }, h("button", { type: "button", class: ["m-book-line", isNow ? "is-now" : ""], style: { paddingInlineStart: 12 + line.depth * 16 + "px" }, disabled: line.spineIndex === null && !line.href && !Number.isInteger(line.dest), "aria-current": isNow ? "true" : undefined, onClick: () => this.visit(line) }, line.label || L("Untitled"))); },
            drawContents() {
                const beginning = this.landmarks.find((one) => one.type === "bodymatter" || one.type === "text");
                return [this.pages.length || this.isPdf ? h("form", { class: "m-book-ask", onSubmit: (event) => { event.preventDefault(); this.goPrinted(); } }, [h(part("q-input"), { modelValue: this.pageLabel, "onUpdate:modelValue": (value) => { this.pageLabel = String(value || ""); }, dense: true, outlined: true, dark: this.theme === "dark", label: L("Go to page"), class: "col" }), this.button("arrow_forward", L("Go##Page"), () => this.goPrinted())]) : null,
                    beginning ? h("button", { type: "button", class: "m-book-line m-book-start", onClick: () => this.visit(beginning) }, L("Beginning of the text")) : null,
                    this.contents.length ? h("ul", { class: "m-book-lines" }, this.contents.map((line) => this.drawLine(line, line === this.line))) : h("p", { class: "m-book-none" }, L("This book has no list of contents."))];
            },
            drawBookmarks() {
                if (!this.bookmarks.length) return h("p", { class: "m-book-none" }, L("No bookmarks. The B key puts one on this page."));
                return h("ul", { class: "m-book-lines" }, this.bookmarks.map((one) => h("li", { key: one.id, class: "m-book-entry" }, [h("button", { type: "button", class: "m-book-line", onClick: () => this.visit(one) }, [one.chapter ? h("div", { class: "m-book-under" }, one.chapter) : null, h("div", {}, one.label || one.text || L("Bookmark")), unsent(one)]), this.isReadOnly ? null : this.button("delete", L("Remove the bookmark"), () => this.$emit("bookmark-remove", { id: one.id }), { dense: true })])));
            },
            drawNotes() {
                if (!this.highlights.length) return h("p", { class: "m-book-none" }, L("No notes. Select some words to mark them."));
                const order = (a, b) => { try { return this.engine.compare(a, b); } catch (err) { return 0; } };
                return h("ul", { class: "m-book-lines" }, this.highlights.slice().sort(order).map((one) => h("li", { key: one.id, class: "m-book-entry" }, [h("button", { type: "button", class: "m-book-line", onClick: () => this.visit(one) }, [h("div", { class: "m-book-quote", "data-book-color": MARKS[one.color] ? one.color : "yellow" }, String(one.text || "").slice(0, 300)), one.note ? h("div", { class: "m-book-note" }, one.note) : null, unsent(one)]),
                    this.isReadOnly ? null : this.button("delete", L("Remove the mark"), () => this.$emit("highlight-remove", { id: one.id }), { dense: true })])));
            },
            drawSearch() {
                return [h("form", { class: "m-book-ask", role: "search", onSubmit: (event) => { event.preventDefault(); this.search(); } }, [h(part("q-input"), { modelValue: this.query, "onUpdate:modelValue": (value) => { this.query = String(value || ""); }, dense: true, outlined: true, dark: this.theme === "dark", type: "search", maxlength: 200, label: L("Words in the book"), class: "col", "data-book-query": "" }), this.button("search", L("Search"), () => this.search())]),
                    this.searchProblem ? h("p", { class: "m-book-none", role: "alert" }, this.searchProblem) : null,
                    this.asked && !this.isSearching && !this.searchProblem ? h("p", { class: "m-book-none" }, [this.finds.length ? countText(this.finds.length, this.after) : this.isSilent ? L("This file is of pictures and has no text to search.") : L("Nothing was found"), this.unread && !this.isSilent ? " " + L("Pages that could not be searched: {count}", { count: this.unread }) : ""]) : null,
                    h("ul", { class: "m-book-lines" }, this.finds.map((one, n) => h("li", { key: n }, h("button", { type: "button", class: ["m-book-line", one === this.found ? "is-now" : ""], "aria-current": one === this.found ? "true" : undefined, "data-book-find": n, onClick: () => this.goFind(one) }, [one.label && (!n || this.finds[n - 1].label !== one.label) ? h("div", { class: "m-book-under" }, one.label) : null, h("div", {}, ["…" + one.before, h("strong", {}, one.words), one.after + "…"])])))),
                    this.isSearching ? h("div", { class: "m-book-none" }, [h(part("q-spinner"), { size: "24px" }), this.progress ? " " + L("Page {page} of {pages}", { page: this.progress.read, pages: this.progress.count }) : ""]) : this.after ? h(part("q-btn"), { flat: true, noCaps: true, color: "primary", label: L("More"), onClick: () => this.search(true) }) : null];
            },
            drawPanel() {
                if (!this.panel) return null;
                const tabs = TABS.filter(([name]) => (name !== "search" || this.canSearch) && (!this.isReadOnly || !["bookmarks", "notes"].includes(name)));
                const draw = { contents: this.drawContents, bookmarks: this.drawBookmarks, notes: this.drawNotes, search: this.drawSearch }[this.panel];
                const move = (event) => { const by = { ArrowRight: 1, ArrowLeft: -1 }[event.key]; if (!by) return; event.preventDefault(); const at = tabs.findIndex(([name]) => name === this.panel); this.panel = tabs[(at + by + tabs.length) % tabs.length][0]; this.$nextTick(() => { const el = this.$refs.panel.querySelector("[role=tab][aria-selected=true]"); if (el) el.focus(); }); };
                return h("aside", { ref: "panel", class: "m-book-panel", "aria-label": L("Contents##Book") }, [
                    h("div", { class: "m-book-tabs" }, [h("div", { role: "tablist", class: "m-book-tablist", onKeydown: move }, tabs.map(([name, text]) => h("button", { type: "button", role: "tab", class: "m-book-tab", tabindex: this.panel === name ? 0 : -1, "aria-selected": String(this.panel === name), "data-book-tab": name, onClick: () => { this.panel = name; } }, L(text)))), this.button("close", L("Close"), () => this.togglePanel(this.panel), { dense: true })]),
                    h("div", { class: "m-book-panel-body", role: "tabpanel" }, draw())
                ]);
            },
            // the colors, over or under the words that are selected
            drawPop() {
                const one = this.selection || this.mark;
                if (!one || !one.rect) return null;
                // a note has more room than the tools alone, and all of it stays to be seen, also over the words
                const { width, height } = this.stage, own = this.isNoting && !this.isReadOnly ? NOTE_HEIGHT + (this.noteProblem ? 50 : 0) : 52;
                const above = one.rect.top > own + 16 || one.rect.bottom > height - own - 16, room = Math.max(8, height - own - 8);
                const x = clamp((one.rect.left + one.rect.right) / 2, Math.min(150, width / 2), Math.max(width - 150, width / 2));
                const style = Object.assign({ left: x + "px" }, above ? { bottom: clamp(height - one.rect.top + 8, 8, room) + "px" } : { top: clamp(one.rect.bottom + 8, 8, room) + "px" });
                const words = String((this.selection || this.mark).text || "");
                return h("div", { ref: "pop", class: "m-book-pop", style, role: "group", "aria-label": L("The selected words") }, [
                    h("div", { class: "m-book-pop-row" }, (this.isReadOnly ? [] : Object.keys(MARKS).map((color) => h("button", { type: "button", class: "m-book-color", "data-book-color": color, "aria-label": L("Mark in {color}", { color: L(COLOR_NAMES[color]) }), title: L(COLOR_NAMES[color]), "aria-pressed": this.mark ? String(this.mark.color === color) : undefined, onClick: () => this.paint(color) }))
                        .concat(this.button("edit_note", L("Note"), () => this.startNote(), { dense: true, "data-book-note": "" }))).concat(words && this.canCopy ? this.button("content_copy", L("Copy"), () => this.copy(words), { dense: true, "data-book-copy": "" }) : null,
                        words && this.canSearch && words.length < 100 ? this.button("search", L("Search for these words"), () => { this.query = words; this.selection = this.mark = null; this.openPanel("search"); this.search(); }, { dense: true }) : null,
                        this.mark && !this.isReadOnly ? this.button("delete", L("Remove the mark"), () => { this.$emit("highlight-remove", { id: this.mark.id }); this.leaveSelection(); }, { dense: true, "data-book-unmark": "" }) : null)),
                    this.isNoting && !this.isReadOnly ? h("form", { class: "m-book-pop-note", onSubmit: (event) => { event.preventDefault(); this.saveNote(); } }, [h("textarea", { value: this.noteText, rows: 3, maxlength: 10000, "aria-label": L("Note"), "aria-describedby": this.noteProblem ? "m-book-note-problem" : undefined, onInput: (event) => { this.typeNote(event.target.value); }, onKeydown: (event) => { if (event.key === "Enter" && (event.ctrlKey || event.metaKey)) { event.preventDefault(); this.saveNote(); } } }), this.noteProblem ? h("div", { id: "m-book-note-problem", class: "m-book-note-problem", "data-book-note-problem": "" }, this.noteProblem) : null, h("div", { class: "m-book-pop-row" }, [
                        h(part("q-btn"), { flat: true, dense: true, noCaps: true, label: L("Cancel"), class: "q-px-sm", "data-book-note-cancel": "", onClick: () => this.leaveSelection() }),
                        h(part("q-btn"), { type: "submit", unelevated: true, dense: true, noCaps: true, color: "primary", label: L("Save"), loading: this.isSaving, class: "q-px-md" })])]) : null
                ]);
            },
            // The password of a PDF is typed here at each opening, and goes nowhere but into its frame. A browser offers to save what is typed in a field of the
            // type password, whatever autocomplete says, and to fill in the account's: this is a field of text that is drawn as dots where the browser can.
            drawLock() {
                const isMasked = !!(root.CSS && root.CSS.supports && root.CSS.supports("-webkit-text-security", "disc"));
                return h("form", { ref: "lock", class: "m-book-state", autocomplete: "off", onSubmit: (event) => { event.preventDefault(); this.givePassword(); } }, [
                    h("p", {}, L("This file is locked with a password.")),
                    h(part("q-input"), { modelValue: this.password, "onUpdate:modelValue": (value) => { this.password = String(value || ""); }, type: isMasked ? "text" : "password", inputClass: "m-book-secret", outlined: true, dense: true, dark: this.theme === "dark", label: L("Password of the file"), autocomplete: isMasked ? "off" : "new-password", autocapitalize: "none", autocorrect: "off", spellcheck: "false", maxlength: 200, error: this.isWrong, errorMessage: L("That password does not open the file."), style: "width:min(300px, 90%)", "data-book-password": "" }),
                    h(part("q-btn"), { type: "submit", unelevated: true, noCaps: true, color: "primary", label: L("Open##Verb") })
                ]);
            },
            drawFootnote() {
                if (!this.footnote) return null;
                const { path, fragment, text } = this.footnote, close = () => { this.footnote = null; if (this.engine) this.engine.focus(); };
                return h("div", { ref: "footnote", class: "m-book-footnote", role: "dialog", "aria-label": L("Note in the book"), tabindex: -1 }, [h("div", { class: "m-book-footnote-text" }, text),
                    h("div", { class: "row justify-end" }, [h(part("q-btn"), { flat: true, noCaps: true, color: "primary", label: L("Go to the note"), onClick: () => { this.footnote = null; this.visit({ path, fragment }); } }), h(part("q-btn"), { flat: true, noCaps: true, label: L("Close"), onClick: close })])]);
            },
            drawOutside() {
                return h(part("q-dialog"), { modelValue: !!this.outside, "onUpdate:modelValue": (isOpen) => { if (!isOpen) this.outside = ""; } }, { default: () => h(part("q-card"), { class: "m-book-outside" }, { default: () => [
                    h(part("q-card-section"), {}, { default: () => [h("h2", { class: "text-h6 q-my-none" }, L("Open this address?")), h("p", { class: "q-mt-sm" }, L("This link leads out of the book.")), h("div", { class: "m-book-address" }, this.outside)] }),
                    h(part("q-card-actions"), { align: "right" }, { default: () => [h(part("q-btn"), { flat: true, noCaps: true, label: L("Copy"), onClick: () => this.copy(this.outside) }), h(part("q-btn"), { flat: true, noCaps: true, label: L("Stay"), onClick: () => { this.outside = ""; } }), h(part("q-btn"), { unelevated: true, noCaps: true, color: "primary", label: L("Open##Verb"), "data-book-open": "", onClick: () => this.openOut(this.outside) })] })
                ] }) });
            },
            drawFoot() {
                const { place } = this;
                const share = this.sliding === null ? (place ? place.fraction : 0) : this.sliding;
                const inChapter = place && !place.isFixed && place.screens > 1 ? L("{page} of {pages} in this chapter", { page: place.screen + 1, pages: place.screens }) : "";
                return h("div", { class: "m-book-foot" }, [
                    h("div", { class: "m-book-foot-line" }, [h("span", { class: "ellipsis m-book-chapter" }, this.line ? this.line.label : ""), h("span", { class: "m-book-count" }, [inChapter, place && place.hasText === false ? L("No text on this page") : "", this.isPdf ? this.pageText() : this.printed ? L("Page {page}", { page: this.printed.label }) : "", this.percent()].filter(Boolean).join(" · "))]),
                    h("div", { class: "m-book-foot-tools" }, [
                        this.button("chevron_left", L("Page back"), () => this.step(-1), { dense: true, "data-book-step": "-1" }),
                        h(part("q-slider"), { modelValue: Math.round(share * 1000), min: 0, max: 1000, class: "col", dense: true, dark: this.theme === "dark", "aria-label": L("Place in the book"), "aria-valuetext": Math.floor(share * 100) + "%", reverse: this.isRtlBook, "onUpdate:modelValue": (value) => { this.sliding = value / 1000; }, onChange: (value) => { this.sliding = null; if (this.engine) this.engine.goShare(value / 1000); } }),
                        this.button("chevron_right", L("Page on"), () => this.step(1), { dense: true, "data-book-step": "1" })])
                ]);
            }
        },
        render() {
            const aside = this.isRtlBook ? -1 : 1;
            const edge = (by, name, text) => h("button", { type: "button", class: ["m-book-edge", by < 0 ? "m-book-edge--left" : "m-book-edge--right"], tabindex: -1, "aria-hidden": "true", title: text, onClick: () => this.step(by * aside) }, h("i", { class: "q-icon material-symbols-outlined" }, name));
            if (!this.framed || this.framedKey !== this.frameKey) { this.framedKey = this.frameKey; this.framed = new Promise((resolve) => { this.frameLoaded = resolve; }); }
            const isOpen = this.phase === "open";
            return h("div", { tabindex: -1, class: ["m-book", "m-book--" + this.theme, this.isNarrow ? "is-narrow" : "", this.isFull ? "is-full" : "", this.panel ? "has-panel" : "", this.isBare && (this.isNarrow || this.isFull) ? "is-bare" : ""], style: { "--m-book-height": this.height || undefined }, onKeydown: this.onKeydown, role: "region", "aria-label": this.bookTitle || L("Book##Media") }, [
                // the tools that are away are found by a keyboard and a screen reader too
                this.isBare && (this.isNarrow || this.isFull) ? h("button", { type: "button", class: "m-visually-hidden", "data-book-tools": "", onClick: () => { this.bare(false); this.$nextTick(() => { const first = this.$refs.bar.querySelector("button"); if (first) first.focus(); }); } }, L("Show the tools")) : null,
                this.drawBar(),
                h("div", { class: "m-book-main" }, [
                    h("div", { class: "m-book-theater" }, [
                        this.notice ? h("div", { class: "m-book-notice", role: "status" }, [h("span", {}, this.notice.text), this.button("close", L("Close"), () => { this.notice = null; }, { dense: true, size: "sm" })]) : null,
                        this.isNarrow ? null : edge(-1, "chevron_left", aside > 0 ? L("Page back") : L("Page on")),
                        h("div", { ref: "stage", class: "m-book-stage" }, [
                            this.phase === "failed" ? h("div", { class: "m-book-state", role: "alert" }, [h("p", {}, this.problem), h(part("q-btn"), { outline: true, noCaps: true, label: L("Try again"), onClick: () => this.start() })])
                                : h("iframe", { ref: "frame", key: this.frameKey, class: "m-book-frame", src: versioned("/bookFrame") + (this.isPdf ? (moqui.assetVersion ? "&" : "?") + "kind=pdf" : ""), title: this.bookTitle || L("Book##Media"), referrerpolicy: "no-referrer", allow: "", onLoad: this.onFrame }),
                            this.isBad && isOpen ? h("div", { class: "m-book-state", role: "alert" }, [h("p", {}, this.isSignedOut ? L(SIGNED_OUT) : this.isBad === "ended" ? L("The browser stopped at this chapter last time.") : this.isBad === "complicated" ? L("This page of the book is too complicated to be shown.") : L("This page of the book could not be shown.")),
                                this.isBad === "ended" ? h(part("q-btn"), { outline: true, noCaps: true, label: L("Show it anyway"), "data-book-anyway": "", onClick: () => this.engine.showEnded() }) : null,
                                this.isBad === "complicated" || this.isBad === "ended" ? h(part("q-btn"), { outline: true, noCaps: true, label: L("Go on to the next one"), onClick: () => this.step(1) }) : h(part("q-btn"), { outline: true, noCaps: true, label: L("Try again"), onClick: () => this.start(this.place || undefined) })]) : null,
                            this.isLocked ? this.drawLock() : this.isWaiting ? h("div", { class: "m-book-state" }, h(part("q-spinner"), { size: "40px" })) : null,
                            this.isOffline && this.phase !== "failed" ? h("div", { class: "m-book-offline", role: "status" }, L("No connection. What is missing comes when there is one again.")) : null,
                            this.drawPop(), this.drawFootnote()
                        ]),
                        this.isNarrow ? null : edge(1, "chevron_right", aside > 0 ? L("Page on") : L("Page back"))
                    ]),
                    this.drawPanel()
                ]),
                this.drawFoot(),
                this.drawOutside(),
                h("div", { class: "m-visually-hidden", role: "status", "aria-live": "polite" }, this.said)
            ]);
        }
    };

    reader.components = { "m-book-reader": Reader };
    if (typeof module !== "undefined" && module.exports) module.exports = reader;
})(globalThis);
