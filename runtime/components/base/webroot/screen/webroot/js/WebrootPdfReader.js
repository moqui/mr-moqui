/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

/*
 * What reads a PDF for m-book-reader (js/WebrootBookReader.js, which loads this file with the first one; docs/interfaces/Books.md, "PDF"):
 * moqui.bookReader.engines.pdf, with the methods that the one for EPUB has. The file is parsed and shown in a frame of its own
 * (js/WebrootBookFrame.js, js/WebrootPdfPage.js), which can ask for nothing: here are its parts asked for by the host's function, a range
 * at a time, and the files of the vendored pdf.js, by name and from a list. What the frame says is taken as text and numbers of limited size.
 *
 * A place in a PDF is {pageNumber, x, y}, the page from 1 and the shares of it from its left and top; that of some words has start and end too,
 * which count the characters of the page's text. structureTag is "pages:<how many>".
 */
(function (root) {
    "use strict";
    const { moqui } = root, reader = moqui.bookReader;
    const { L, clamp, wait, versioned, statusOf, listened, bytesOf, notes, silent, LOAD, STILL, BEAT, MOST_SILENT, MARKS, NOTED } = reader.parts;

    const LIBS = "/libs/pdfjs/", OWN = /^(cmaps\/[\w-]{1,60}\.bcmap|standard_fonts\/Foxit\w{1,40}\.pfb|openjpeg\.wasm|jbig2\.wasm)$/;
    const CHUNK = 65536, PIECE = 2 * 1024 * 1024, AT_ONCE = 5;
    // Of a server that gives no ranges a file is taken whole up to the first; more than the second is not asked for at once (a damaged file is
    // looked through whole), and the third is the largest there can be, as the parser has a place in memory for all of it
    const MOST_WHOLE = 64 * 1024 * 1024, MOST_ASKED = 256 * 1024 * 1024, MOST_FILE = 1536 * 1024 * 1024;
    // What a frame may say in a second, saved up for ten; and how many files of pdf.js it may ask for
    const MOST_HEARD = 200, MOST_FILES = 600;
    const FAILS = {
        damaged: "This file is damaged, or is no PDF.", complicated: "This file is too complicated to be shown.", tooLarge: "This file is too large to be shown here.",
        encrypted: "This file is locked in a way that is not known here.", unsupported: "This browser cannot show a PDF here.", failed: "The file could not be read."
    };
    // The bytes of a file of pdf.js; a request that is not answered is made once more
    async function ownFile(name, signal) {
        const get = () => listened(async (ends, heard) => {
            const answer = await root.fetch(versioned(LIBS + name), { signal: ends });
            if (!answer.ok) throw new Error("no " + name);
            heard();
            return bytesOf(answer, heard);
        }, signal);
        try { return await get(); } catch (err) { if (!err.isQuiet) throw err; return get(); }
    }
    // the scripts of pdf.js as text, once for the page
    let scripts = null;
    const scriptsOf = () => scripts || (scripts = Promise.all(["pdf.min.mjs", "pdf.worker.min.mjs", "pdf.renderer.min.mjs"].map(async (name) => new root.TextDecoder().decode(await ownFile(name)))).catch((err) => { scripts = null; throw err; }));

    const num = (value, low, high) => clamp(Number(value) || 0, low, high);
    const text = (value, most) => (typeof value === "string" ? value.slice(0, most) : "");
    const pageOf = (one) => Number(one && (one.pageNumber || one.page || (one.locator && one.locator.page))) || 0;
    const yOf = (one) => Number(one && (one.y !== undefined ? one.y : one.top !== undefined ? one.top : one.locator && one.locator.top)) || 0;
    let readers = 0;

    function pdf(vm) {
        const myself = "p" + ++readers, signal = new root.AbortController(), history = [];
        let holder = null, control = null, port = null, isOver = false, self = null, lastId = 0, frameId = 0;
        let count = 0, labels = null, tag = "", book = "", length = 0, etag = "", first = null, whole = null;
        const tells = (name, ...given) => { if (!isOver && vm.engine === self) vm[name](...given); };
        const say = (message, given) => { if (port) port.postMessage(message, given || []); };

        // ---- the file, by ranges ----

        class Stop extends Error { constructor(why) { super(why); this.why = why; } }
        // The bytes [from, to) of the file. A connection that is lost is waited for as long as the book is open,
        // and a request that is not answered (listened) is made again.
        async function range(from, to) {
            if (whole) return whole.slice(from, to);
            if (first && to <= first.byteLength) return first.slice(from, to);
            for (let tries = 1, silences = 0; !isOver; tries++) {
                let answer = null, after = 0, given = null;
                try {
                    await listened(async (ends, heard) => {
                        answer = await vm.loadMember("", { what: "range", range: "bytes=" + from + "-" + (to - 1), structureTag: tag, signal: ends });
                        heard();
                        const isPart = answer.status === 206;
                        if (isPart || (answer.status === 200 && !(Number(answer.headers.get("Content-Length")) > MOST_WHOLE))) given = await bytesOf(answer, heard, isPart ? to - from : MOST_WHOLE);
                    }, signal.signal);
                } catch (err) {
                    if (isOver) break;
                    const status = statusOf(err);
                    if (err.isMuch) throw new Stop(answer.status === 206 ? "failed" : "tooLarge");
                    if (err.isQuiet) silences += 1;
                    // of an answer that broke off the rest is asked for again
                    answer = status ? { status, headers: new root.Headers() } : null;
                }
                const status = answer ? answer.status : 0;
                if (status === 206 || status === 200) {
                    try {
                        const isPart = status === 206, [, begin, end, all] = isPart ? /^bytes (\d+)-(\d+)\/(\d+)$/.exec(answer.headers.get("Content-Range") || "") || [] : [0, 0, 0, answer.headers.get("Content-Length")];
                        const now = answer.headers.get("ETag") || "";
                        if (isPart && Number(begin) !== from) throw new Stop("failed");
                        if (length && ((isPart && Number(all) !== length) || (etag && now && now !== etag))) throw new Stop("changed");
                        if (!isPart && Number(all) > MOST_WHOLE) { if (answer.body) answer.body.cancel().catch(() => {}); throw new Stop("tooLarge"); }
                        const bytes = given;
                        if (!isPart) { if (bytes.byteLength > MOST_WHOLE) throw new Stop("tooLarge"); whole = bytes; length = bytes.byteLength; return whole.slice(from, to); }
                        if (!bytes.byteLength || bytes.byteLength > Number(end) - Number(begin) + 1) throw new Stop("failed");
                        if (!length) { length = Number(all); etag = now; }
                        if (vm.isOffline) vm.isOffline = false;
                        return bytes;
                    } catch (err) { if (err instanceof Stop) throw err; console.warn("m-book-reader: an answer that is none", err); }
                } else if (status === 409 || status === 412 || (status === 416 && length)) throw new Stop("changed");
                else if (status === 401) tells("onSignedOut");
                else if (status && status !== 429 && status < 500) throw new Stop("failed");
                if (status !== 401) after = answer ? Number(answer.headers.get("Retry-After")) || 0 : 0;
                // the first is given up, as nothing is open yet
                if (!length && (tries >= 7 || silences >= 3)) throw new Stop(status === 401 ? "signedOut" : "failed");
                if (tries === 4 || silences) vm.isOffline = true;
                await wait(after ? after * 1000 : Math.min(8000, 250 * 2 ** Math.min(tries, 6) * (0.7 + Math.random() * 0.6)));
            }
            throw new Stop("over");
        }
        // Those that were asked for last go first: pdf.js asks ahead for much that no page waits for
        const queue = [];
        let running = 0;
        const pump = () => {
            while (!isOver && running < AT_ONCE && queue.length) {
                const job = queue[queue.length - 1], size = Math.min(PIECE, job.end - job.at);
                const part = { from: job.at, to: job.at + size };
                job.at += size;
                job.open += 1;
                if (job.at >= job.end) queue.splice(queue.indexOf(job), 1);
                running += 1;
                fill(job, part).then(() => {
                    job.open -= 1;
                    if (job.at >= job.end && !job.open && job.port === port) say({ t: "range", begin: job.begin, bytes: job.bytes }, [job.bytes]);
                }, (err) => {
                    const { why } = err;
                    if (why === "changed") tells("onChanged"); else if (why !== "over" && !isOver) stop(why || "failed");
                }).finally(() => { running -= 1; pump(); });
            }
        };
        // a server, or an app, may give less than was asked for
        async function fill(job, part) {
            for (let { from } = part; from < part.to;) {
                const bytes = await range(from, part.to);
                if (!job.bytes) job.bytes = new root.ArrayBuffer(job.end - job.begin);
                new Uint8Array(job.bytes).set(new Uint8Array(bytes), from - job.begin);
                from += bytes.byteLength;
            }
        }
        let files = 0;
        async function giveFile(id, name) {
            let bytes = null;
            if (++files <= MOST_FILES && OWN.test(name)) try { bytes = await ownFile(name, signal.signal); } catch (err) { console.warn("m-book-reader: " + name, err); }
            say({ t: "file", id, bytes }, bytes ? [bytes] : []);
        }

        // ---- the net: pages at which the browser stopped (js/WebrootBookReader.js, notes) ----

        const drawing = new Map();
        const keyOf = (page) => LOAD + "." + myself + "." + page;
        const unnote = (page) => { if (drawing.delete(page)) notes.remove(keyOf(page)); };
        const onHidden = () => { if (root.document.hidden) Array.from(drawing).forEach(([page, one]) => { if (!one.seenAt || Date.now() - one.seenAt < STILL) unnote(page); }); };
        root.document.addEventListener("visibilitychange", onHidden);
        let ended = new Map(), quiet = 0, beaten = 0, isMending = false, order = 0;
        notes.beat();
        const beat = root.setInterval(() => {
            const time = Date.now(), isLate = time - beaten > BEAT * 1.8;
            beaten = time;
            notes.beat();
            if (!port || isMending) return;
            quiet = isLate || root.document.hidden ? 0 : quiet + 1;
            say({ t: "alive", n: ++order });
            drawing.forEach((one, page) => { if (quiet > 2 || (one.seenAt && time - one.seenAt > STILL)) silent.add(keyOf(page)); });
            if (quiet > MOST_SILENT) mend();
        }, BEAT);
        // The frame gives no sign of life: it goes, and comes anew without the page that was begun last
        async function mend() {
            isMending = true;
            const page = Array.from(drawing.keys()).pop(), { place } = vm;
            console.warn("m-book-reader: the PDF gave no sign of life and was closed", page);
            Array.from(drawing.keys()).forEach((one) => { if (one === page) { NOTED.delete(keyOf(one)); drawing.delete(one); } else unnote(one); });
            if (page) ended.set(page, (ended.get(page) || []).concat(keyOf(page)));
            const had = root.document.activeElement === holder;
            disconnect();
            const iframe = await vm.reframe();
            isMending = false;
            quiet = 0;
            if (isOver || !iframe) return;
            try { await start(iframe); await begin(place ? { page: place.pageNumber, y: place.y, x: place.x } : { edge: "start" }); if (had) self.focus(); } catch (err) { if (!isOver) stop("complicated"); }
        }

        // ---- the frame ----

        let wasOpened = null, went = new Map(), searches = new Map();
        // It cannot be shown, or not any more
        function stop(why) {
            const said = why === "signedOut" ? null : L(FAILS[why] || FAILS.failed);
            if (wasOpened) { const { reject } = wasOpened; wasOpened = null; reject(Object.assign(new Error(why), { said, why })); return; }
            if (isOver || vm.engine !== self) return;
            vm.stop();
            vm.fail(said || L(FAILS.failed), why);
        }
        function disconnect() {
            if (port) { port.onmessage = null; port.close(); }
            if (control) { control.onmessage = null; control.close(); }
            port = control = null;
            queue.length = 0;
            went.forEach((done) => done(""));
            searches.forEach((done) => done(null));
            went.clear();
            searches.clear();
        }
        let heardOf = 0, since = Date.now();
        const isFlood = () => { const time = Date.now(); heardOf = Math.max(0, heardOf - ((time - since) * MOST_HEARD) / 1000) + 1; since = time; return heardOf > MOST_HEARD * 10; };
        // The frame, its script, and the file in it, as far as it can be opened
        async function start(iframe) {
            const outer = new root.MessageChannel(), inner = new root.MessageChannel();
            const code = scriptsOf(), begun = first ? null : range(0, CHUNK);
            if (begun) begun.catch(() => {});
            holder = iframe;
            control = outer.port1;
            port = inner.port1;
            frameId = ++lastId;
            const opened = new Promise((resolve, reject) => { wasOpened = { resolve, reject }; });
            opened.catch(() => {});
            const mine = port;
            const ready = new Promise((resolve) => {
                port.onmessage = ({ data }) => {
                    if (mine !== port || !data || typeof data.t !== "string") return;
                    quiet = 0;
                    if (data.t === "ready") { resolve(); return; }
                    if (data.t !== "need" && data.t !== "file" && isFlood()) { console.warn("m-book-reader: the PDF's frame said too much and was closed"); stop("complicated"); return; }
                    heard(data);
                };
            });
            control.onmessage = ({ data }) => { if (data && data.t === "left") stop("failed"); };
            holder.contentWindow.postMessage({ t: "book" }, root.location.origin, [outer.port2]);
            control.postMessage({ t: "open", id: frameId, title: vm.bookTitle || L("Book##Media") }, [inner.port2]);
            placeFrame();
            const [main, worker, renderer] = await code.catch((err) => { console.warn("m-book-reader", err); throw Object.assign(new Error("no script"), { why: "failed", said: L(FAILS.failed) }); });
            first = first || await begun.catch((err) => { throw Object.assign(err, { said: err.why === "signedOut" ? null : L(FAILS[err.why] || FAILS.failed) }); });
            if (length > MOST_FILE) throw Object.assign(new Error("too large"), { why: "tooLarge", said: L(FAILS.tooLarge) });
            await Promise.race([ready, opened]);
            if (isOver || mine !== port) throw new Stop("over");
            // by the memory of the device, in GB, where the browser says it (at most 8, and in Chrome alone); a phone that does not is taken for a small one
            const memory = Number(root.navigator.deviceMemory) || (root.matchMedia("(pointer: coarse)").matches ? 3 : 8), isSmall = memory <= 4;
            say({ t: "code", main, worker, renderer, limits: Object.assign(isSmall ? { pixels: 5e6, all: 20e6, image: 40e6 } : { pixels: 16e6, all: 64e6, image: 120e6 }, { page: memory >= 8 ? 1e9 : memory >= 4 ? 5e8 : memory >= 3 ? 3e8 : 2e8 }),
                words: { page: L("Page {page}"), noText: L("This page is a picture. Its words cannot be found, marked or read aloud."), tooMuch: L("This page has too much text for it to be found, marked or read aloud."),
                    complicated: L("This page is too complicated to be shown."), bad: L("This page could not be shown."), ended: L("The browser stopped at this page last time."), anyway: L("Show it anyway"), link: L("Link") } });
            // what it is given is gone from here, and may be asked for once more
            say({ t: "open", length, first: first.slice(0), view: viewOf() });
            return opened;
        }
        const placeFrame = () => { if (control) control.postMessage({ t: "place", list: [{ id: frameId, x: 0, y: 0, width: vm.stage.width, height: vm.stage.height, scale: 1, isShown: true, title: vm.bookTitle || L("Book##Media") }] }); };
        const viewOf = () => vm.viewOf();
        const markOf = (one) => ({ id: String(one.id), page: pageOf(one), start: Number.isInteger(one.start) ? one.start : null, end: Number.isInteger(one.end) ? one.end : null, y: yOf(one), text: String(one.text || "").slice(0, 20000), color: MARKS[one.color] ? one.color : "yellow", isNoted: !!one.note });
        const marksOf = () => vm.highlights.filter(pageOf).slice(0, 5000).map(markOf);
        const findOf = (one) => ({ page: one.pageNumber, start: one.start, end: one.end, text: "" });
        const ask = (at, reason) => new Promise((resolve) => { const id = ++lastId; went.set(id, resolve); say({ t: "go", id, at, reason }); });
        function begin(at) {
            return new Promise((resolve) => { const id = ++lastId; went.set(id, resolve); say({ t: "begin", id, at, ended: Array.from(ended.keys()), marks: marksOf(), view: viewOf() }); if (vm.finds.length) self.applyFinds(); });
        }
        const rectOf = (rect) => (rect ? { left: num(rect.left, -1e5, 1e5), right: num(rect.right, -1e5, 1e5), top: num(rect.top, -1e5, 1e5), bottom: num(rect.bottom, -1e5, 1e5) } : null);
        const spotOf = (one) => ({ pageNumber: Math.round(num(one.page, 1, 1e6)), x: num(one.x, 0, 1), y: num(one.y, 0, 1) });
        function heard(data) {
            if (data.t === "need") {
                const begin = Math.max(0, Math.floor(Number(data.begin) || 0)), end = Math.min(length, Math.floor(Number(data.end) || 0));
                if (!(end > begin)) return;
                if (end - begin > MOST_ASKED) { stop("damaged"); return; }
                queue.push({ port, begin, end, at: begin, open: 0, bytes: null });
                pump();
            } else if (data.t === "file") giveFile(data.id, text(data.name, 200));
            else if (data.t === "password") vm.askPassword(!!data.isWrong);
            else if (data.t === "opened") { if (wasOpened) { const { resolve } = wasOpened; wasOpened = null; resolve(data); } }
            else if (data.t === "failed") stop(FAILS[data.why] ? data.why : "failed");
            else if (data.t === "note") { const page = Math.round(num(data.page, 1, 1e6)); drawing.set(page, { seenAt: 0 }); notes.add(keyOf(page), book, page); wait(0).then(() => say({ t: "may", page })); }
            else if (data.t === "placed") { const one = drawing.get(data.page); if (one) one.seenAt = Date.now(); }
            else if (data.t === "drawn" || data.t === "gone") unnote(data.page);
            else if (data.t === "anyway") { notes.drop(ended.get(data.page) || []); ended.delete(data.page); }
            else if (data.t === "contents") vm.contents = (Array.isArray(data.list) ? data.list : []).slice(0, 5000).map((one, n) => ({ n, label: text(one.label, 400), depth: num(one.depth, 0, 6), spineIndex: one.page ? Math.round(num(one.page, 1, 1e6)) - 1 : null, y: num(one.y, 0, 1), dest: Number.isInteger(one.dest) ? one.dest : null, href: text(one.href, 4000), fragment: "" }));
            else if (data.t === "place") told(data);
            else if (data.t === "went") { const done = went.get(data.id); went.delete(data.id); if (done) done(["same", "text", "none"].includes(data.how) ? data.how : ""); }
            else if (data.t === "zoom") tells("onZoom", num(data.zoom, 0, 500));
            else if (data.t === "end") tells("onEnd");
            else if (data.t === "link") self.goPlace(data.page ? { pageNumber: num(data.page, 1, 1e6) } : { dest: Number(data.dest) });
            else if (data.t === "out") tells("onOut", text(data.href, 4000));
            else if (data.t === "noCopy") tells("onNoCopy");
            else if (data.t === "select") {
                const list = (Array.isArray(data.list) ? data.list : []).slice(0, 5).map((one) => Object.assign(spotOf(one), { start: num(one.start, 0, 1e7), end: num(one.end, 0, 1e7), text: text(one.text, 20000).replace(/\s+/g, " "), structureTag: tag, rect: rectOf(one.rect) }));
                tells("onSelect", list.length ? Object.assign({}, list[0], { parts: list, text: list.map((one) => one.text).join(" ") }) : null);
            } else if (data.t === "mark") tells("onMark", text(data.id, 200), rectOf(data.rect));
            else if (data.t === "tap") tells("onTap", num(data.x, 0, 1), !!data.isTouch);
            else if (data.t === "key") tells("onKey", { key: text(data.key, 20), ctrlKey: !!data.ctrlKey, shiftKey: !!data.shiftKey, isFrame: true });
            else if (data.t === "found") { const done = searches.get(data.id); searches.delete(data.id); if (done) done(data); }
        }
        // the place as the component has it; `page` is what stands on the page as its number
        function told(data) {
            const spot = spotOf(data), index = spot.pageNumber - 1, label = labels && labels[index];
            // words that came after the place are of it, and as wanted as it was
            const reason = data.reason === "words" ? lastReason : ["turn", "go"].includes(data.reason) ? data.reason : "layout";
            lastReason = reason;
            tells("onPlace", Object.assign(spot, { text: text(data.text, 200), structureTag: tag, spineIndex: index, ids: [], screen: 0, screens: 1, isFixed: true, isEnd: !!data.isEnd, count, label: label || String(spot.pageNumber), hasText: data.hasText === null ? null : !!data.hasText,
                until: { pageNumber: num(data.until && data.until.page, 1, 1e6), y: num(data.until && data.until.y, 0, 1) }, upper: num(data.upper, 0, 1), percent: num(data.percent, 0, 1e4), fraction: data.isEnd ? 1 : Math.min(0.9999, (index + spot.y) / count), how: text(data.how, 20) }), reason);
        }
        let lastReason = "layout";

        // ---- opening, and going from place to place ----

        const remember = () => { const { place } = vm; if (place) { history.push({ page: place.pageNumber, x: place.x, y: place.y }); if (history.length > 50) history.shift(); } tells("onHistory", history.length > 0); };
        async function goTo(position, reason, move) {
            const page = pageOf(position), run = move || ((at) => ask(at, reason));
            const share = { share: num((position && position.fraction) || (page - 1) / count, 0, 1) }, isChanged = !!position && !!position.structureTag && position.structureTag !== tag;
            if (!page && !(position && position.fraction > 0)) return await run({ edge: "start" }) === "" ? "" : "start";
            if (page && (!isChanged || position.text)) {
                const how = await run({ page, y: yOf(position), x: Number(position.x) || 0, text: String(position.text || ""), isChanged });
                if (how !== "none") return how;
                // `begin` is said once, and then it goes from there
                return await ask(share, "layout") === "" ? "" : "share";
            }
            return await (move ? move(share) : ask(share, "layout")) === "" ? "" : "share";
        }
        async function open(pkg, iframe, size, position) {
            if (!vm.loadMember) throw new Error("loadMember is needed for a PDF");
            notes.watch();
            const said = await start(iframe);
            if (isOver) return "";
            count = Math.round(num(said.count, 1, 1e6));
            labels = Array.isArray(said.labels) ? said.labels.slice(0, count).map((one) => text(one, 40)) : null;
            tag = "pages:" + count;
            book = ("pdf " + text(said.print, 100) + " " + length).slice(0, 200);
            Object.assign(vm, { bookTitle: vm.bookTitle || text(said.title, 300), canCopy: said.canCopy !== false, isRtlBook: !!said.isRtl });
            placeFrame();
            ended = await notes.ended(book);
            if (isOver) return "";
            return goTo(position, "layout", begin);
        }
        self = {
            open, structureTag: () => tag,
            turn(by) { say({ t: "turn", by, how: "button" }); },
            compare: (a, b) => pageOf(a) - pageOf(b) || yOf(a) - yOf(b) || (a.start || 0) - (b.start || 0),
            // a bookmark is of the page that is read, wherever on it
            isAt: (one, place) => pageOf(one) === place.pageNumber || (self.compare(one, place) >= 0 && self.compare(one, place.until) < 0),
            fieldsOf: ({ pageNumber, x, y, text: words, label, structureTag, fraction, isEnd }) => ({ pageNumber, x, y, text: words, label, structureTag, fraction, isEnd }),
            markOf: ({ pageNumber, x, y, start, end, structureTag }) => ({ pageNumber, x, y, start, end, structureTag }),
            goTo: (position) => { remember(); return goTo(position, "go"); },
            goShare(share) { remember(); return ask({ share }, "go"); },
            goPlace(to) {
                if (to.href) { tells("onOut", to.href); return Promise.resolve(false); }
                remember();
                const page = pageOf(to) || (to.spineIndex >= 0 && to.spineIndex !== null ? to.spineIndex + 1 : 0);
                if (page) return ask({ page, y: yOf(to), x: Number(to.x) || 0, start: Number.isInteger(to.start) ? to.start : to.text && to.color ? 0 : undefined, end: Number.isInteger(to.end) ? to.end : to.text && to.color ? 1 : undefined, text: String(to.text || "") }, "go").then((how) => how === "same");
                return Number.isInteger(to.dest) ? ask({ dest: to.dest }, "go").then((how) => how === "same") : Promise.resolve(false);
            },
            async back() { const last = history.pop(); tells("onHistory", history.length > 0); if (last) await ask(last, "go"); },
            // the page by what stands on it, else by its number
            pageOf(label) {
                const wanted = label.toLowerCase(), index = labels ? labels.findIndex((one) => one.toLowerCase() === wanted) : -1, number = /^\d+$/.test(wanted) ? Number(wanted) : 0;
                return index >= 0 ? { pageNumber: index + 1 } : number >= 1 && number <= count ? { pageNumber: number } : null;
            },
            givePassword(words) { say({ t: "password", text: words }); },
            async search({ query, after, limit, signal: own }) {
                const id = ++lastId;
                if (own) own.addEventListener("abort", () => { if (searches.delete(id)) say({ t: "stop" }); }, { once: true });
                const found = await new Promise((resolve) => { searches.set(id, resolve); say({ t: "search", id, query, after, limit }); });
                if (!found || found.isFailed) return { reasonCode: "failed" };
                return { after: found.after, read: num(found.read, 0, count), count, silent: num(found.silent, 0, count), unreadCount: num(found.unread, 0, count),
                    matchList: (Array.isArray(found.list) ? found.list : []).slice(0, limit).map((one) => { const line = reader.lineAt(vm.contents, one.page - 1, [], num(one.y, 0, 1)); return Object.assign(spotOf(one), { start: num(one.start, 0, 1e7), end: num(one.end, 0, 1e7), label: [line && line.label, L("Page {page}", { page: (labels && labels[one.page - 1]) || one.page })].filter(Boolean).join(", "), before: one.before, words: one.words, after: one.after }); }) };
            },
            resize() { placeFrame(); },
            applyView() { say({ t: "view", view: viewOf() }); },
            applyMarks() { say({ t: "marks", list: marksOf() }); },
            applyFinds() { say({ t: "finds", list: vm.finds.slice(0, 2000).map(findOf), found: vm.found && vm.found.pageNumber ? findOf(vm.found) : null }); },
            unselect() { say({ t: "unselect" }); },
            focus() { if (!holder || !holder.contentWindow || !control) return; holder.focus(); control.postMessage({ t: "focus", id: frameId }); },
            close() {
                isOver = true;
                signal.abort();
                root.clearInterval(beat);
                root.document.removeEventListener("visibilitychange", onHidden);
                notes.beaten = 0;
                Array.from(drawing.keys()).forEach(unnote);
                if (control) control.postMessage({ t: "close", id: frameId });
                disconnect();
                holder = first = whole = null;
            },
            state: () => ({ length, running, waiting: queue.length, drawing: drawing.size, ended: Array.from(ended.keys()) })
        };
        return self;
    }
    pdf.frame = "pdf";
    reader.engines.pdf = pdf;
    if (typeof module !== "undefined" && module.exports) module.exports = pdf;
})(globalThis);
