/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

/*
 * A PDF, shown in the one frame that js/WebrootBookFrame.js makes for it (GET /bookFrame?kind=pdf; docs/interfaces/Books.md, "PDF"): an
 * opaque origin, with a policy that lets it ask for nothing. js/WebrootPdfReader.js hands it the vendored pdf.js as text, the parts of the
 * file as pdf.js asks for them, and character maps, fonts and decoders by name.
 *
 * The file is a stranger's. It is parsed in a worker and drawn in another, so neither holds this page up, and both can be ended: a page of
 * the file that takes too long is broken off. Here are only its picture, its text over that, unseen, and its links. No script of a file
 * runs, as the part of pdf.js that would run one is not there; no form is made, no attached file is opened, and a link is only told.
 *
 * It takes a port once, from the document around it, and over it
 *   code {main, worker, renderer, words, limits}   open {length, first, view}   begin {ended, at, marks}   range {begin, bytes}   file {id, bytes}   password {text}
 *   may {page} (it is noted)   view {view}   go {id, at, reason}   turn {by, how}   marks {list}   finds {list, found}   unselect   anyway {page}   alive {n}
 *   search {id, query, after, limit}   stop
 * and tells
 *   ready   need {begin, end}   file {id, name}   password {isWrong}   opened {...}   contents {list}   failed {why}   note {page} (it begins with that page)
 *   placed {page} (its picture and text are there)   drawn {page} (they are on the screen)   gone {page}   place {...}   went {id, how}   zoom {zoom}   end
 *   out {href}   select {...}   mark {id, rect}   tap {x, isTouch}   key {...}   found {id, ...}   alive {n}
 * Pages are numbers from 1 outside, and an index `i` from 0 in here. y and x are shares of a page, from its top and left.
 */
(function () {
    "use strict";
    const { nonce } = document.currentScript;
    // no policy covers WebRTC in every browser
    ["RTCPeerConnection", "webkitRTCPeerConnection", "RTCDataChannel"].forEach((name) => { try { window[name] = undefined; } catch (err) { /* it stays */ } });
    let port = null;
    const say = (message, given) => { if (port) port.postMessage(message, given || []); };
    const clamp = (value, low, high) => Math.max(low, Math.min(high, value));
    const wait = (ms) => new Promise((resolve) => window.setTimeout(resolve, ms));
    const el = (name, className, parent) => { const made = document.createElement(name); if (className) made.className = className; if (parent) parent.append(made); return made; };
    const bare = (text) => text.replace(/\s+/g, " ").trim();

    // How long a page may be worked at while nothing is waited for, how long of that without a step on, and how often the workers may be ended in five minutes.
    // One that goes on and on without a step fills the memory in some ten seconds.
    const MOST_WORK = 25000, MOST_STEP = 9000, MOST_OPENING = 60000, MOST_RESTARTS = 8;
    // Of the text of a page: pieces, and characters. Of its links; of the parts of its structure
    const MOST_PIECES = 20000, MOST_TEXT = 400000, MOST_LINKS = 2000, MOST_PARTS = 5000;
    // The longest side of a page as it is shown, the most it is made larger to fit, and how long the strip of all pages may be: browsers cannot lay out more
    const MOST_SIDE = 30000, MOST_FIT = 4, MOST_STRIP = 6e6;
    const GAP = 12, POINT = 96 / 72;
    let limits = { pixels: 16e6, all: 64e6, image: 120e6, page: 1e9 }, words = {};

    let lib = null, doc = null, task = null, workers = [], sources = null, isRendered = false;
    let count = 0, wide = null, high = null, known = null, usual = { w: 612, h: 792 };
    let view = null, isOver = false;

    // ---- the parts of the frame ----

    const css = new CSSStyleSheet();
    css.replaceSync(`html, body { margin: 0; height: 100%; overflow: hidden; }
    main { position: fixed; inset: 0; overflow: auto; overflow-anchor: none; outline: none; touch-action: pan-x pan-y; overscroll-behavior: contain; background: var(--ground); font: 16px/1.4 system-ui, sans-serif; }
    .strip { position: relative; transform-origin: 0 0; overflow: hidden; }
    .page { position: absolute; background: #fff; box-shadow: 0 1px 4px rgba(0,0,0,.35); overflow: hidden; contain: strict; user-select: text; }
    .page canvas { position: absolute; left: 0; top: 0; width: 100%; height: 100%; display: block; }
    main.dim .page > canvas { filter: brightness(.72); }
    main.dim .page { background: #b8b8b8; }
    main.invert .page > canvas { filter: invert(.9) hue-rotate(180deg); }
    main.invert .page { background: #1a1a1a; }
    .page.is-waiting::after { content: ""; position: absolute; left: calc(50% - 14px); top: min(40%, 40vh); width: 28px; height: 28px; box-sizing: border-box; border: 3px solid rgba(128,128,128,.35); border-top-color: rgba(128,128,128,.95); border-radius: 50%; }
    @media (prefers-reduced-motion: no-preference) { .page.is-waiting::after { animation: turn 1s linear infinite; } }
    @keyframes turn { to { transform: rotate(1turn); } }
    .said { position: absolute; inset: 0; display: flex; flex-direction: column; gap: 12px; align-items: center; justify-content: center; padding: 16px; text-align: center; color: #222; background: #f4f4f4; z-index: 3; }
    .said button { min-height: 36px; padding: 4px 16px; font: inherit; }
    .text { position: absolute; inset: 0; line-height: 1; letter-spacing: normal; word-spacing: normal; text-align: initial; text-size-adjust: none; -webkit-text-size-adjust: none; forced-color-adjust: none; transform-origin: 0 0; z-index: 1;
        --text-scale: calc(var(--total-scale-factor) * var(--min-font-size, 1)); --back: calc(1 / var(--min-font-size, 1)); }
    main .text { mix-blend-mode: multiply; }
    main.invert .text { mix-blend-mode: screen; }
    .text span, .text br { position: absolute; color: transparent; white-space: pre; cursor: text; transform-origin: 0 0; }
    .text .markedContent { position: static; }
    .text span:not(.markedContent) { --font-height: 0; --scale-x: 1; --rotate: 0deg; font-size: calc(var(--text-scale) * var(--font-height)); transform: rotate(var(--rotate)) scaleX(var(--scale-x)) scale(var(--back)); }
    .text ::selection { background: rgba(60,120,240,.32); color: transparent; }
    .text br::selection { background: transparent; }
    .text .rest { position: absolute; inset: 100% 0 0; display: block; cursor: default; user-select: none; z-index: -1; }
    .text.is-selecting .rest { top: 0; }
    .links { position: absolute; inset: 0; z-index: 2; pointer-events: none; }
    .links a { position: absolute; pointer-events: auto; cursor: pointer; }
    .links a:hover { background: rgba(80,130,240,.14); }
    .links a:focus-visible { outline: 2px solid #1a5fb4; outline-offset: 1px; }
    .unseen { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; }`);
    // colors of the marks, by the settings; the dot of `drawn`
    const looks = new CSSStyleSheet(), dot = new CSSStyleSheet();
    document.adoptedStyleSheets = [css, looks, dot];
    const main = el("main"), strip = el("div", "strip", main);
    main.tabIndex = 0;

    // ---- the file, by the reader ----

    // what was asked for and has not come: while there is something, a page is not at work but waits
    let missing = 0, lastFile = 0;
    const files = new Map(), ranges = new Map();
    const fileOf = (name) => new Promise((resolve, reject) => { const id = ++lastFile; files.set(id, { resolve, reject, name }); missing += 1; say({ t: "file", id, name }); });
    // pdf.js asks by the kind of a file and its name, which a PDF may have a say in: the reader gives those that it knows
    const DIRECTORIES = { cMapUrl: "cmaps/", standardFontDataUrl: "standard_fonts/", wasmUrl: "" };
    class Files { fetch({ kind, filename }) { return fileOf((DIRECTORIES[kind] ?? "?") + filename); } }
    let transport = null;
    const transportOf = (length, first) => {
        const made = new lib.PDFDataRangeTransport(length, first.slice(0));
        made.requestDataRange = (begin, end) => {
            if (made !== transport) return;
            const key = begin + "-" + end;
            if (!ranges.has(key)) { ranges.set(key, begin); missing += 1; }
            say({ t: "need", begin, end });
        };
        made.abort = () => {};
        return made;
    };

    let file = null, password = "", askPassword = null;
    // A module of pdf.js as a plain script: Chrome starts no worker from a module that is made of bytes where the origin is opaque. The
    // modules import nothing, and what they export the worker has no use for; the address of one is asked for only where a decoder is not given.
    // The start of each worker, as text: a few bytes of a file may unpack to gigabytes, so what a worker takes is counted, by the piece, for the page that
    // it is at, and in all. Over `most` it says so and is given nothing more, and it is ended. Counted are the memory of numbers (what a stream unpacks to, a
    // picture, that of WebAssembly) and canvases; what was sent away counts until its page is gone. Of lists what is added to them is counted, and the steps of
    // a drawing that are sent, each as a rough number of bytes.
    // The file itself has one piece, once, which fills as its parts come.
    function guard(most, file) {
        const SMALL = 4096, sent = new Map(), boxes = new WeakMap(), root = self, tell = root.postMessage.bind(root);
        let live = 0, away = 0, before = 0, few = 0, added = 0, page = -1, isOver = false, hasFile = false;
        const leave = (box) => { live -= box.n; box.n = 0; };
        const freed = new FinalizationRegistry(leave);
        const stop = (why) => { if (!isOver) { isOver = true; tell({ moquiOver: why, page }); } throw new RangeError("too much memory"); };
        const add = (n) => {
            if (isOver) stop();
            if (n < SMALL) { few += n; if (few > most.page) stop("page"); return; }
            if (n === file && !hasFile) { hasFile = true; live += n; before += n; most.all += n; return; }
            if (n > most.piece || live - before + (sent.get(page) || 0) + n > most.page) stop("page");
            if (live + away + n > most.all) stop("all");
            live += n;
        };
        const longer = (n) => { added += n; if (added > most.page) stop("page"); };
        const { push } = Array.prototype;
        Object.defineProperty(Array.prototype, "push", { configurable: true, writable: true, value(one) { const n = arguments.length; if ((added += 40 * n) > most.page) stop("page"); if (n !== 1) return push.apply(this, arguments); this[this.length] = one; return this.length; } });
        const keep = (one, n) => { if (n < SMALL) return one; const box = { n }; freed.register(one, box); boxes.set(one, box); return one; };
        const drop = (one) => { const box = boxes.get(one); if (!box) return 0; const { n } = box; leave(box); return n; };
        const wrap = (name, sizeOf, keyOf) => { if (root[name]) root[name] = new Proxy(root[name], { construct(T, given, to) { const n = sizeOf(given, T); add(n); const made = to === root[name] ? new T(...given) : Reflect.construct(T, given, to); if (n >= SMALL) keep(keyOf ? keyOf(made) : made, n); return made; } }); };
        ["Int8", "Uint8", "Uint8Clamped", "Int16", "Uint16", "Int32", "Uint32", "Float32", "Float64", "BigInt64", "BigUint64"].forEach((name) => {
            const { prototype } = root[name + "Array"], cut = Object.getPrototypeOf(prototype).slice;
            wrap(name + "Array", ([a], T) => (typeof a === "number" ? a : a && typeof a === "object" && !("byteLength" in a && !("length" in a)) ? a.length || 0 : 0) * T.BYTES_PER_ELEMENT, (made) => made.buffer);
            Object.defineProperty(prototype, "slice", { configurable: true, writable: true, value(...given) { const made = cut.apply(this, given); add(made.byteLength); return made.byteLength < SMALL ? made : (keep(made.buffer, made.byteLength), made); } });
        });
        wrap("ArrayBuffer", ([n]) => Number(n) || 0);
        wrap("ImageData", ([a, b]) => (typeof a === "number" ? a * b * 4 : 0));
        const { grow } = WebAssembly.Memory.prototype;
        WebAssembly.Memory.prototype.grow = function (pages) { add(pages * 65536); return grow.call(this, pages); };
        if (root.OffscreenCanvas) {
            wrap("OffscreenCanvas", ([w, h]) => w * h * 4);
            const { prototype } = root.OffscreenCanvas;
            ["width", "height"].forEach((name) => {
                const own = Object.getOwnPropertyDescriptor(prototype, name);
                Object.defineProperty(prototype, name, { configurable: true, enumerable: true, get: own.get, set(value) { drop(this); const n = value * (name === "width" ? this.height : this.width) * 4; add(n); own.set.call(this, value); keep(this, n); } });
            });
        }
        if (root.OffscreenCanvasRenderingContext2D) { const { prototype } = root.OffscreenCanvasRenderingContext2D, { getImageData } = prototype; prototype.getImageData = function (x, y, w, h, ...more) { const n = Math.abs(w * h) * 4; add(n); return keep(getImageData.call(this, x, y, w, h, ...more), n); }; }
        const pictureOf = (one, n) => { try { add(n); } catch (err) { one.close(); throw err; } return keep(one, n); };
        const { createImageBitmap } = root;
        if (createImageBitmap) root.createImageBitmap = async (...given) => { const made = await createImageBitmap.apply(root, given); return pictureOf(made, made.width * made.height * 4); };
        ["ImageBitmap", "VideoFrame"].forEach((name) => { if (!root[name]) return; const { prototype } = root[name], { close } = prototype; prototype.close = function () { drop(this); close.call(this); }; });
        if (root.ImageDecoder) {
            // how large a JPEG says it is, which may be more than the file says of it
            const sizeOf = (data) => { if (!data || !data.length || data[0] !== 0xff) return 0; for (let k = 2; k < data.length - 9;) { if (data[k] !== 0xff) { k += 1; continue; } const mark = data[k + 1]; if (mark >= 0xc0 && mark <= 0xcf && ![0xc4, 0xc8, 0xcc].includes(mark)) return ((data[k + 5] << 8) | data[k + 6]) * ((data[k + 7] << 8) | data[k + 8]) * 4; k += mark === 0xff ? 1 : mark === 0 || (mark >= 0xd0 && mark <= 0xd8) ? 2 : 2 + ((data[k + 2] << 8) | data[k + 3]); } return 0; };
            const { prototype } = root.ImageDecoder, { decode } = prototype, sizes = new WeakMap();
            root.ImageDecoder = new Proxy(root.ImageDecoder, { construct(T, given) { const n = sizeOf(given[0].data); if (n > most.piece) add(n); const made = new T(...given); sizes.set(made, n); return made; } });
            prototype.decode = async function (...given) { const n = sizes.get(this) || 0; add(n); live -= n >= SMALL ? n : 0; const made = await decode.apply(this, given); pictureOf(made.image, n || made.image.codedWidth * made.image.codedHeight * 4); return made; };
        }
        // The browser unpacks what it is given at once, so it is given little at a time
        const { DecompressionStream: Unpack, TransformStream: Through } = root;
        if (Unpack) root.DecompressionStream = function (name) {
            const cut = new Through({ transform(piece, next) { for (let k = 0; k < piece.length; k += 16384) next.enqueue(piece.subarray(k, k + 16384)); } });
            const counted = new Through({ transform(piece, next) { add(piece.byteLength); keep(piece.buffer, piece.byteLength); next.enqueue(piece); } });
            return { writable: cut.writable, readable: cut.readable.pipeThrough(new Unpack(name)).pipeThrough(counted) };
        };
        // what goes to the page of the application's frame, or to the worker that draws, is there and no longer here
        root.postMessage = (message, given, ...more) => {
            if (message && message.chunk && message.chunk.fnArray) longer(message.chunk.fnArray.length * 250);
            const list = Array.isArray(given) ? given : (given && given.transfer) || [], n = list.reduce((sum, one) => sum + drop(one), 0);
            if (n) { sent.set(page, (sent.get(page) || 0) + n); away += n; }
            tell(message, given, ...more);
        };
        root.addEventListener("message", ({ data }) => {
            if (!data || data.moquiPage === undefined) return;
            if (data.isGone) { away -= sent.get(data.moquiPage) || 0; sent.delete(data.moquiPage); return; }
            if (data.moquiPage !== page) { page = data.moquiPage; before = live; few = 0; added = 0; }
        });
    }
    // A module of pdf.js as a plain script (above), behind its guard
    const plainScript = (source, share) => "(" + guard + ")(" + JSON.stringify({ piece: limits.image * 4, page: Math.round(limits.page * share), all: Math.round(limits.page * share * 1.6) }) + "," + file.length + ");(()=>{'use strict';" + source.replace(/\bexport\s*\{[^}]*\};?\s*$/, "").replaceAll("import.meta.url", "''") + "\n})();";
    // The two workers, and the document in them. Without a second one (an old browser) pdf.js draws in here, in steps.
    async function openDocument() {
        const start = (source, share) => {
            const url = URL.createObjectURL(new Blob([plainScript(source, share)], { type: "text/javascript" })), made = new Worker(url);
            window.setTimeout(() => URL.revokeObjectURL(url), 30000);
            made.addEventListener("message", ({ data }) => { if (data && data.moquiOver && workers.includes(made)) over = over || { isAll: data.moquiOver === "all", i: data.page }; });
            return made;
        };
        over = null;
        workers = [start(sources.worker, 1)];
        lib.GlobalWorkerOptions.workerPort = workers[0];
        lib.GlobalWorkerOptions.rendererPorts = [];
        if (canRender && lib.FeatureTest.isOffscreenCanvasSupported) { workers.push(start(sources.renderer, 0.6)); lib.GlobalWorkerOptions.rendererPorts = [workers[1]]; }
        isRendered = workers.length > 1;
        ranges.clear();
        missing = files.size;
        transport = transportOf(file.length, file.first);
        // Small steps in a large file: pdf.js looks at each page of a list of pages that has no parts, and in a book of scans each is by its picture.
        // No address of the fonts is given: pdf.js would write it into the styles, and no policy lets it be asked for (Files has them by name).
        // enableXfa and its forms stay off, as is what loads by itself; system fonts stand in for the usual ones where there are any
        task = lib.getDocument({ range: transport, length: file.length, rangeChunkSize: file.length > 32e6 ? 16384 : 65536, disableAutoFetch: true, disableStream: true, enableXfa: false, isEvalSupported: false, stopAtErrors: false, verbosity: 0,
            useWorkerFetch: false, useSystemFonts: file.hasFonts, BinaryDataFactory: Files, cMapUrl: "cmaps/", cMapPacked: true, wasmUrl: "wasm/",
            maxImageSize: limits.image, canvasMaxAreaInBytes: limits.pixels * 4, password: password || undefined });
        const mine = task;
        task.onPassword = (give, reason) => { askPassword = (text) => { askPassword = null; password = text; give(text); }; say({ t: "password", isWrong: reason === lib.PasswordResponses.INCORRECT_PASSWORD }); };
        const made = await within(mine.promise, { most: MOST_OPENING });
        if (mine !== task) throw new Gone();
        doc = made;
    }
    // Whether the usual serif letters are in this system: else those that came with pdf.js are taken
    const hasSystemFonts = () => new window.FontFace("m-probe", 'local("Times New Roman"), local("Liberation Serif"), local("Times")').load().then(() => true, () => false);
    function endWorkers() {
        workers.forEach((one) => one.terminate());
        workers = [];
        transport = null;
        if (task) { const old = task; task = null; old.promise.catch(() => {}); old.destroy().catch(() => {}); }
        doc = null;
    }

    // ---- what takes too long ----

    class Stuck extends Error {}
    class Gone extends Error {}
    class Lost extends Error {}
    const isGone = (err) => err instanceof Gone || (!!err && err.name === "RenderingCancelledException");
    // what a worker said when it had taken too much memory, for its page or in all (guard)
    let over = null;
    const tellWorkers = (i, isGone) => workers.forEach((one) => one.postMessage({ moquiPage: i, isGone }));
    // The answer of a worker, or Stuck when it was at work for longer than `most` with nothing to wait for; Gone once `isWanted` says no
    // Given the slot of a page, all that is done for it until it is there counts together.
    const within = (promise, { most = MOST_WORK, isWanted, onGone, slot } = {}) => new Promise((resolve, reject) => {
        const mine = task;
        let spent = 0, last = Date.now(), still = 0, steps = slot ? slot.steps : 0;
        const clock = window.setInterval(() => {
            const time = Date.now(), passed = Math.min(1000, time - last);
            last = time;
            if (mine !== task || isOver || (isWanted && !isWanted())) { end(reject, new Gone()); if (onGone) onGone(spent); return; }
            if (over) { end(reject, new Stuck("too much")); return; }
            if (missing || askPassword || document.hidden) return;
            spent += passed;
            still += passed;
            if (slot) { slot.spent += passed; if (slot.steps !== steps) { ({ steps } = slot); still = 0; } }
            if (Math.max(spent, slot ? slot.spent : 0) > most || still > (most === MOST_WORK ? MOST_STEP : most)) end(reject, new Stuck("too long"));
        }, 200);
        const end = (run, value) => { window.clearInterval(clock); run(value); };
        promise.then((value) => (over ? end(reject, new Stuck("too much")) : end(resolve, value)), (err) => end(reject, over && !isGone(err) ? new Stuck("too much") : err));
    });
    // The page that was left while a worker was at it: when the next one gets no answer it is this one that holds the worker up
    let suspect = -1;
    // Where the worker that draws is lost, pdf.js would go on in here, which could stand still then: it is started anew. One that never drew
    // anything (an old browser) is done without, and each page is noted before it.
    let canRender = true, hasRendered = false, losses = 0;
    // pages that are not drawn: "complicated", "ended" (the browser stopped there last time) or "bad"
    const bad = new Map();
    // Both workers anew, without the page that held them up. When all that is kept is too much no page is at fault, unless it is at it again
    let crowded = -1, starts = [];
    async function restart(i) {
        const isAll = !!over && over.isAll && crowded !== over.i, at = over ? over.i : suspect >= 0 && suspect !== i ? suspect : i;
        suspect = -1;
        crowded = isAll ? over.i : -1;
        if (at >= 0 && !isAll) spoil(at, "complicated");
        slots.forEach((slot) => { slot.proxy = null; if (!slot.hasCanvas && !bad.has(slot.i)) slot.state = ""; });
        endWorkers();
        starts = starts.filter((time) => Date.now() - time < 300000).concat(isAll ? [] : Date.now());
        if (starts.length > MOST_RESTARTS) { fail("complicated"); throw new Gone(); }
        try { await openDocument(); } catch (err) { if (!isGone(err)) fail("complicated"); throw new Gone(); }
    }
    const fail = (why) => { if (isOver) return; isOver = true; endWorkers(); say({ t: "failed", why }); };

    // ---- where the pages are ----

    let isPair = false, rows = 0, tops = new Float64Array(1), scales = new Float32Array(0), origin = 0, now = 0, bar = 0;
    const rowOf = (i) => (isPair ? (i + 1) >> 1 : i);
    const pagesOf = (r) => { if (!isPair) return [r]; const list = r ? [2 * r - 1, 2 * r].filter((i) => i < count) : [0]; return view.isRtl ? list.reverse() : list; };
    const firstOf = (r) => (isPair ? (r ? 2 * r - 1 : 0) : r);
    const isPaged = () => view.isPaged;
    const heightOf = (r) => Math.max(...pagesOf(r).map((i) => high[i])) * scales[r];
    const widthOf = (r) => { const list = pagesOf(r); return list.reduce((sum, i) => sum + wide[i], 0) * scales[r] + (list.length - 1) * 4; };
    const edge = () => (main.clientWidth < 600 ? 0 : GAP);
    // how wide a scroll bar is here; nothing has a width before the frame has its place
    function barOf() {
        const probe = el("div", "", document.body);
        probe.style.cssText = "position:absolute;visibility:hidden;overflow:scroll;width:60px;height:60px";
        const wide = probe.offsetWidth - probe.clientWidth;
        probe.remove();
        return wide;
    }
    function measure() {
        bar = bar || barOf();
        size = { w: main.offsetWidth, h: main.offsetHeight };
        const width = main.offsetWidth - (view.fit === "page" && isPaged() ? 0 : bar), height = main.offsetHeight;
        isPair = view.columns === 2 || (view.columns === 0 && isPaged() && view.fit === "page" && width > height * 1.25);
        if (count < 2) isPair = false;
        rows = isPair ? 1 + (count >> 1) : count;
        tops = new Float64Array(rows + 1);
        scales = new Float32Array(rows);
        const roomX = Math.max(50, width - 2 * edge()), roomY = Math.max(50, height - (edge() ? 2 * GAP : 0));
        let at = edge();
        for (let r = 0; r < rows; r++) {
            let w = 0, h = 0, n = 0;
            const first = firstOf(r), last = isPair && r ? Math.min(count - 1, first + 1) : first;
            for (let i = first; i <= last; i++) { w += wide[i]; h = Math.max(h, high[i]); n += 1; }
            const across = Math.min(MOST_FIT * POINT, (roomX - (n - 1) * 4) / w);
            scales[r] = Math.min(view.fit === "zoom" ? (view.zoom / 100) * POINT : view.fit === "page" ? Math.min(across, roomY / h) : across, MOST_SIDE / Math.max(w, h));
            tops[r] = at;
            at += h * scales[r] + GAP;
        }
        tops[rows] = at;
    }
    // of a row, from the top of the strip as it is now
    const topOf = (r) => (isPaged() ? Math.max(edge(), (main.clientHeight - heightOf(r)) / 2) : tops[r] - origin);
    const boxOf = (i) => {
        const r = rowOf(i), scale = scales[r], inner = Math.max(main.clientWidth, widthOf(r) + 2 * edge());
        let left = (inner - widthOf(r)) / 2;
        for (const one of pagesOf(r)) { if (one === i) break; left += wide[one] * scale + 4; }
        const height = high[i] * scale;
        return { left, top: topOf(r) + (heightOf(r) - height) / 2, width: wide[i] * scale, height, scale };
    };
    const rowAt = (y) => { if (isPaged()) return now; let low = 0, end = rows - 1; while (low < end) { const mid = (low + end + 1) >> 1; if (tops[mid] <= y) low = mid; else end = mid - 1; } return low; };
    // the strip is moved under the window when a long file does not fit in one
    function sizeStrip() {
        let width = main.clientWidth;
        const [from, to] = isPaged() ? [now, now] : [rowAt(main.scrollTop + origin), rowAt(main.scrollTop + origin + main.clientHeight)];
        for (let r = Math.max(0, from - 2); r <= Math.min(rows - 1, to + 2); r++) width = Math.max(width, widthOf(r) + 2 * edge());
        strip.style.width = width + "px";
        strip.style.height = (isPaged() ? Math.max(main.clientHeight, heightOf(now) + 2 * edge()) : Math.min(tops[rows] - origin, MOST_STRIP)) + "px";
        // a swipe across is a turn, where there is nothing to move across
        main.style.touchAction = isPaged() && !isWide() ? "pan-y" : "";
    }
    // Of two pages beside each other, the one that was gone to or read: it is the place until the person goes on
    let aimed = -1;
    const pageOf = (r) => (isPair && aimed >= 0 && rowOf(aimed) === r ? aimed : firstOf(r));
    // The place is that of the window's top, {i, x, y} of a page, with where the window was then. A window stands at whole points only, so the place is not
    // read from it again until the person moves it: each time it would be a little off, and at the top of a page the page before.
    let held = null, isAway = false, size = { w: 0, h: 0 };
    const isMeasured = () => !isAway && main.offsetWidth === size.w && main.offsetHeight === size.h;
    const placeFrom = (top, left) => {
        const line = top + edge() + (isPaged() ? 0 : 4);
        let r = rowAt(line);
        // between two pages it is the next one
        if (!isPaged() && r < rows - 1 && line >= tops[r] + heightOf(r)) r += 1;
        const i = pageOf(r), box = boxOf(i);
        return { i, x: box.width > main.clientWidth + 1 ? clamp((left - box.left) / box.width, 0, 1) : 0, y: clamp((top - (isPaged() ? 0 : origin) + edge() - box.top) / box.height, 0, 1) };
    };
    const topNow = () => main.scrollTop + (isPaged() ? 0 : origin);
    const hold = ({ i, x, y }) => { held = { i, x, y, top: topNow(), left: main.scrollLeft }; return held; };
    function read() {
        if (held && (!isMeasured() || ((!isPaged() || rowOf(held.i) === now) && Math.abs(topNow() - held.top) < 1.5 && Math.abs(main.scrollLeft - held.left) < 1.5))) return held;
        return hold(placeFrom(topNow(), main.scrollLeft));
    }
    let ownScroll = 0, goal = null;
    function scrollTo(top, left, isSmooth) {
        if (!isPaged()) {
            const at = clamp(top, 0, Math.max(0, tops[rows] - main.clientHeight)), is = at - origin;
            if ((is < 1e5 && origin > 0) || is > MOST_STRIP - 1e5) { origin = tops[rows] <= MOST_STRIP ? 0 : Math.max(0, Math.floor(Math.min(at - MOST_STRIP / 2, tops[rows] - MOST_STRIP))); sizeStrip(); isSmooth = false; }
            top = at - origin;
        }
        ownScroll = Date.now();
        const isGliding = isSmooth && view.isMoving;
        goal = isGliding ? { point: placeFrom(top + (isPaged() ? 0 : origin), left === undefined ? main.scrollLeft : left), at: ownScroll } : null;
        main.scrollTo({ top, left: left === undefined ? main.scrollLeft : left, behavior: isGliding ? "smooth" : "instant" });
    }
    // The point of the window at (cx, cy) as a point of a page
    function pointAt(cx, cy) {
        const r = rowAt(main.scrollTop + origin + cy), list = pagesOf(r);
        let best = list[0], box = boxOf(best);
        list.forEach((i) => { const one = boxOf(i); if (main.scrollLeft + cx >= one.left) { best = i; box = one; } });
        return { i: best, x: clamp((main.scrollLeft + cx - box.left) / box.width, -0.2, 1.2), y: clamp((main.scrollTop + cy - box.top) / box.height, -0.2, 1.2) };
    }
    // and back: scroll so that the point of a page is there
    function putPoint(point, cx, cy, isSmooth) {
        if (isPaged() && rowOf(point.i) !== now) { now = rowOf(point.i); sizeStrip(); }
        const box = boxOf(point.i);
        scrollTo(box.top + (isPaged() ? 0 : origin) + point.y * box.height - cy, point.x <= 0 && !cx ? box.left - edge() : box.left + point.x * box.width - cx, isSmooth);
    }
    // Lay all out anew, and keep the place: that of the window's top, or of the point that is given
    function relayout(change, point) {
        // on its way somewhere: that is the place
        const kept = !wide || !rows ? null : point ? pointAt(point.cx, point.cy) : goal && Date.now() - goal.at < 700 ? goal.point : read();
        goal = null;
        if (kept) aimed = kept.i;
        if (change) change();
        measure();
        if (isPaged() && kept) now = rowOf(kept.i);
        now = clamp(now, 0, rows - 1);
        origin = 0;
        if (!isPaged() && kept && tops[rows] > MOST_STRIP) origin = Math.max(0, Math.floor(clamp(tops[rowOf(kept.i)] - MOST_STRIP / 2, 0, tops[rows] - MOST_STRIP)));
        sizeStrip();
        slots.forEach((slot) => putPage(slot));
        if (kept) { putPoint(kept, point ? point.cx : 0, point ? point.cy : edge()); if (point) { held = null; read(); } else hold(kept); }
        refresh();
    }
    function setSize(i, w, h) {
        if (known[i] && Math.abs(wide[i] - w) < 0.01 && Math.abs(high[i] - h) < 0.01) return;
        const isNew = Math.abs(wide[i] - w) > 0.01 || Math.abs(high[i] - h) > 0.01;
        known[i] = 1;
        if (isNew) relayout(() => { wide[i] = w; high[i] = h; });
    }

    // ---- the pages that are there ----

    const slots = new Map();
    let shown = [];
    function putPage(slot) {
        const box = boxOf(slot.i);
        Object.assign(slot.el.style, { left: box.left + "px", top: box.top + "px", width: box.width + "px", height: box.height + "px" });
        slot.el.style.setProperty("--total-scale-factor", box.scale);
        slot.scale = box.scale;
    }
    function mount(i) {
        const node = el("div", "page", strip), slot = { i, el: node, scale: 1, state: bad.has(i) ? "bad" : "", spent: 0, steps: 0, hasCanvas: false, drawnAt: 0, proxy: null, text: null, isTexted: false, isNoted: false, detail: null };
        node.setAttribute("role", "group");
        node.setAttribute("aria-label", (words.page || "").replace("{page}", labels ? labels[i] || i + 1 : i + 1));
        node.dataset.page = i + 1;
        slots.set(i, slot);
        putPage(slot);
        if (bad.has(i)) tellBad(slot);
        return slot;
    }
    function unmount(slot) {
        slots.delete(slot.i);
        slot.el.remove();
        slot.el.querySelectorAll("canvas").forEach((canvas) => { canvas.width = canvas.height = 0; });
        if (slot.isNoted) say({ t: "gone", page: slot.i + 1 });
        if (slot.proxy) { try { slot.proxy.cleanup(); } catch (err) { /* it is at work */ } tellWorkers(slot.i, true); }
        drawMarks();
    }
    const isShown = (i) => shown.includes(i);
    function refresh() {
        if (!rows) return;
        const top = main.scrollTop + origin, first = rowAt(top), last = isPaged() ? now : rowAt(top + main.clientHeight - 1);
        shown = [];
        for (let r = first; r <= last && shown.length < 60; r++) if (isPaged() || tops[r + 1] - GAP > top) shown.push(...pagesOf(r));
        // the ones beside are there too, for whoever reads on; in pages they are not seen
        const wanted = new Set(shown);
        [first - 1, last + 1].forEach((r) => { if (r >= 0 && r < rows) pagesOf(r).forEach((i) => wanted.add(i)); });
        slots.forEach((slot, i) => { if (!wanted.has(i)) unmount(slot); });
        Array.from(wanted).sort((a, b) => a - b).forEach((i) => { const slot = slots.get(i) || mount(i); slot.el.style.visibility = isPaged() && !shown.includes(i) ? "hidden" : ""; reachLinks(slot); });
        // in the order of the pages, for whoever hears them
        const order = Array.from(slots.keys()).sort((a, b) => a - b);
        // only what is new is put in its place: what is moved loses the focus and the selection
        order.forEach((i, n) => { const { el: node } = slots.get(i); if (strip.children[n] !== node) strip.insertBefore(node, strip.children[n]); });
        pump();
    }
    // Tab goes to the links that are seen, not first to those of the page before
    const reachLinks = (slot) => slot.el.querySelectorAll(".links a").forEach((one) => { one.tabIndex = shown.includes(slot.i) ? 0 : -1; });
    const TELLS = { complicated: "complicated", ended: "ended", bad: "bad" };
    function tellBad(slot) {
        slot.el.classList.remove("is-waiting");
        slot.el.querySelectorAll(".said").forEach((one) => one.remove());
        const why = bad.get(slot.i), box = el("div", "said", slot.el);
        el("p", "", box).textContent = words[TELLS[why]] || "";
        if (why !== "ended") return;
        const button = el("button", "", box);
        button.type = "button";
        button.textContent = words.anyway || "";
        button.addEventListener("click", () => anyway(slot.i));
    }
    function anyway(i) { say({ t: "anyway", page: i + 1 }); bad.delete(i); const slot = slots.get(i); if (slot) { slot.el.querySelectorAll(".said").forEach((one) => one.remove()); slot.state = ""; } pump(); }
    function spoil(i, why) {
        bad.set(i, why);
        const slot = slots.get(i);
        if (slot) { slot.state = "bad"; tellBad(slot); if (slot.isNoted) { slot.isNoted = false; say({ t: "gone", page: i + 1 }); } }
    }

    // ---- drawing, one thing at a time ----

    const ratioOf = (slot) => {
        const dots = Math.min(window.devicePixelRatio || 1, 3), w = wide[slot.i] * slot.scale, h = high[slot.i] * slot.scale;
        // of one of the pages that are shown together, its part of what all may have
        const most = Math.min(limits.pixels, limits.all / Math.max(1, slots.size));
        return Math.min(dots, Math.sqrt(most / Math.max(1, w * h)), 16000 / Math.max(w, h, 1));
    };
    const needsCanvas = (slot) => slot.state !== "bad" && (!slot.hasCanvas || Math.abs(slot.drawnAt / (slot.scale * ratioOf(slot)) - 1) > 0.02);
    const needsText = (slot) => slot.state !== "bad" && slot.hasCanvas && !slot.isTexted;
    // the part of a page that is seen, sharper than all of it could be
    const partOf = (slot) => {
        const dots = Math.min(window.devicePixelRatio || 1, 3);
        if (ratioOf(slot) > dots * 0.9 || !slot.hasCanvas) return null;
        const box = boxOf(slot.i), left = Math.max(0, main.scrollLeft - box.left), top = Math.max(0, main.scrollTop - box.top);
        const width = Math.min(box.width - left, main.clientWidth), height = Math.min(box.height - top, main.clientHeight);
        return width > 1 && height > 1 ? { left, top, width, height, dots: Math.min(dots, Math.sqrt(limits.pixels / (width * height))) } : null;
    };
    const isSamePart = (a, b) => !!a && !!b && ["left", "top", "width", "height"].every((name) => Math.abs(a[name] - b[name]) < 2) && a.scale === b.scale;
    let isAtWork = false, resting = true;
    async function pump() {
        if (isAtWork || !doc || isOver) return;
        isAtWork = true;
        try {
            for (;;) {
                if (isOver || !doc) return;
                const seen = shown.map((i) => slots.get(i)).filter(Boolean), beside = Array.from(slots.values()).filter((slot) => !isShown(slot.i));
                const slot = seen.find(needsCanvas) || seen.find(needsText) || (resting && seen.find((one) => { const part = partOf(one); return part && one.state !== "bad" && !isSamePart(one.detail && one.detail.part, Object.assign(part, { scale: one.scale })); })) || beside.find(needsCanvas) || beside.find(needsText);
                if (!slot) return;
                tellWorkers(slot.i);
                try {
                    if (needsCanvas(slot)) await draw(slot);
                    else if (needsText(slot)) await putText(slot);
                    else await drawPart(slot);
                } catch (err) {
                    // a page whose text takes too long, or cannot be read, is still seen
                    if (err instanceof Stuck && slot.hasCanvas && slot.isTexted) { putNoText(slot, "tooMuch"); await restart(-1); }
                    else if (err instanceof Stuck) await restart(slot.i);
                    else if (err instanceof Lost) { if (!hasRendered && ++losses > 1) canRender = false; await restart(-1); }
                    else if (!isGone(err) && slot.hasCanvas && slot.isTexted) putNoText(slot, "noText");
                    else if (!isGone(err)) { console.warn("m-book-reader: a page was not drawn", slot.i + 1, err); spoil(slot.i, "bad"); }
                }
            }
        } catch (err) { if (!isGone(err)) console.warn("m-book-reader", err); } finally { isAtWork = false; }
    }
    // The reader notes the page before anything is done with it, so that the browser has the note if it stops there
    const allowed = new Map();
    const note = (slot) => { if (slot.isNoted) return Promise.resolve(); slot.isNoted = true; say({ t: "note", page: slot.i + 1 }); return new Promise((resolve) => { allowed.set(slot.i, resolve); window.setTimeout(resolve, 2000); }); };
    const proxyOf = async (slot, isWanted) => {
        if (!slot.proxy) {
            const { i } = slot, proxy = await within(doc.getPage(i + 1), { isWanted, slot });
            if (slots.get(i) !== slot) throw new Gone();
            slot.proxy = proxy;
            const { width, height } = proxy.getViewport({ scale: 1 });
            if (width > 0 && height > 0 && Number.isFinite(width * height)) setSize(i, width, height);
        }
        return slot.proxy;
    };
    async function render(slot, canvas, viewport, transform) {
        const isWanted = () => slots.get(slot.i) === slot, proxy = slot.proxy;
        const made = proxy.render({ canvas, viewport, transform, background: "#ffffff" });
        let isLost = false;
        made.onContinue = (goOn) => { slot.steps += 1; if (isRendered && !made.isWorkerRendering) { isLost = true; made.cancel(); } else goOn(); };
        try {
            await within(made.promise, { slot, isWanted, onGone: (spent) => { made.cancel(); if (spent > 1500) suspect = slot.i; } });
            suspect = -1;
            hasRendered = true;
        } catch (err) { if (isLost) throw new Lost(); if (err instanceof Stuck) made.cancel(); throw err; }
    }
    async function draw(slot) {
        const isWanted = () => slots.get(slot.i) === slot;
        if (!slot.hasCanvas) { slot.state = "drawing"; window.setTimeout(() => { if (slot.state === "drawing") slot.el.classList.add("is-waiting"); }, 400); await note(slot); }
        const proxy = await proxyOf(slot, isWanted);
        if (!isWanted()) throw new Gone();
        const { scale } = slot, ratio = ratioOf(slot), viewport = proxy.getViewport({ scale: scale * ratio }), canvas = el("canvas");
        canvas.width = Math.max(1, Math.round(viewport.width));
        canvas.height = Math.max(1, Math.round(viewport.height));
        canvas.setAttribute("aria-hidden", "true");
        await render(slot, canvas, viewport, null);
        const old = slot.el.querySelector("canvas:not(.part)");
        if (old) { old.replaceWith(canvas); old.width = old.height = 0; } else slot.el.prepend(canvas);
        Object.assign(slot, { hasCanvas: true, drawnAt: scale * ratio, state: "drawn" });
        slot.el.classList.remove("is-waiting");
        if (slot.isTexted) { dropPart(slot); slot.spent = 0; }
    }
    const dropPart = (slot) => { if (slot.detail) { slot.detail.canvas.remove(); slot.detail.canvas.width = 0; slot.detail = null; } };
    async function drawPart(slot) {
        const part = Object.assign(partOf(slot) || {}, { scale: slot.scale });
        if (!part.width) return;
        await proxyOf(slot);
        const canvas = el("canvas", "part"), { dots } = part, viewport = slot.proxy.getViewport({ scale: slot.scale * dots });
        canvas.width = Math.round(part.width * dots);
        canvas.height = Math.round(part.height * dots);
        canvas.setAttribute("aria-hidden", "true");
        await render(slot, canvas, viewport, [1, 0, 0, 1, -part.left * dots, -part.top * dots]);
        dropPart(slot);
        slot.spent = 0;
        if (slot.scale !== part.scale) return;
        const percent = (value, of) => (value / of) * 100 + "%", w = wide[slot.i] * slot.scale, h = high[slot.i] * slot.scale;
        Object.assign(canvas.style, { left: percent(part.left, w), top: percent(part.top, h), width: percent(part.width, w), height: percent(part.height, h) });
        slot.el.querySelector("canvas:not(.part)").after(canvas);
        slot.detail = { canvas, part };
    }
    // Say when what is there was drawn. A browser draws beside the scripts, but holds the frames back that change something as long as an
    // earlier one is not drawn: a dot changes twice, and the third frame says that the first was drawn (js/WebrootBookPage.js has it too)
    let drawing = [];
    function tellDrawn(i) {
        say({ t: "placed", page: i + 1 });
        drawing.push(i);
        if (drawing.length > 1) return;
        let step = 0;
        const list = drawing, next = () => {
            if (++step === 3) { drawing = []; dot.replaceSync(""); list.forEach((one) => { const slot = slots.get(one); if (slot) slot.isNoted = false; say({ t: "drawn", page: one + 1 }); }); return; }
            dot.replaceSync("main::after{content:'';position:fixed;left:0;top:0;width:1px;height:1px;background:rgba(128,128,128," + (step === 1 ? ".004" : ".008") + ")}");
            window.requestAnimationFrame(next);
        };
        window.requestAnimationFrame(next);
    }

    // ---- the text of a page ----

    // The text of pages as {str, items, starts}, those that were read last, up to so many characters
    const texts = new Map(), MOST_KEPT = 12e6;
    let kept = 0;
    async function textOf(i, isWanted, proxy, slot) {
        if (texts.has(i)) return texts.get(i);
        const page = proxy || await within(doc.getPage(i + 1), { isWanted });
        const content = await within(page.getTextContent({ includeMarkedContent: true }), { isWanted, slot });
        const base = page.getViewport({ scale: 1 }), items = content.items.filter((one) => typeof one.str === "string");
        let str = "";
        const starts = [], isMuch = items.length > MOST_PIECES || content.items.length > MOST_PIECES * 3 || items.reduce((sum, one) => sum + one.str.length, 0) > MOST_TEXT;
        if (!isMuch) items.forEach((one) => { starts.push(str.length); str += one.str + (one.hasEOL ? "\n" : ""); });
        const yOf = (n) => { const { transform, height } = items[n], [, y] = base.convertToViewportPoint(transform[4], transform[5]); return clamp((y - (height || Math.abs(transform[3]) || 0)) / base.height, 0, 1); };
        const made = { str, starts, isMuch, content: isMuch ? null : content, yOf, folded: null };
        if (!proxy) made.content = null;
        texts.set(i, made);
        kept += str.length + 1000;
        for (const [old, one] of texts) { if (kept <= MOST_KEPT) break; if (slots.has(old) || old === i) continue; texts.delete(old); kept -= one.str.length + 1000; }
        return made;
    }
    const pieceAt = (text, offset) => { let low = 0, end = text.starts.length - 1; while (low < end) { const mid = (low + end + 1) >> 1; if (text.starts[mid] <= offset) low = mid; else end = mid - 1; } return low; };
    const outside = (href) => { try { const url = new URL(String(href).slice(0, 4000)); return url.protocol === "https:" || url.protocol === "http:" ? url.href : ""; } catch (err) { return ""; } };
    const textless = new Map();
    function putNoText(slot, why) {
        textless.set(slot.i, why);
        slot.hasText = false;
        slot.spent = 0;
        el("p", "unseen", slot.el).textContent = words[why] || "";
        tellDrawn(slot.i);
        if (isShown(slot.i)) tellSoon("layout");
    }
    async function putText(slot) {
        if (textless.has(slot.i)) { slot.isTexted = true; putNoText(slot, textless.get(slot.i)); return; }
        const isWanted = () => slots.get(slot.i) === slot, proxy = await proxyOf(slot, isWanted);
        if (texts.has(slot.i) && !texts.get(slot.i).content && !texts.get(slot.i).isMuch) { kept -= texts.get(slot.i).str.length + 1000; texts.delete(slot.i); }
        slot.isTexted = true;
        const text = await textOf(slot.i, isWanted, proxy, slot);
        if (text.content && /\S/.test(text.str)) {
            const box = el("div", "text"), layer = new lib.TextLayer({ textContentSource: text.content, container: box, viewport: proxy.getViewport({ scale: slot.scale }) });
            await layer.render();
            text.content = null;
            if (!isWanted()) throw new Gone();
            box.removeAttribute("data-main-rotation");
            Object.assign(box.style, { width: "", height: "" });
            const spans = layer.textDivs;
            Object.assign(slot, { text, spans, numbers: new Map(spans.map((span, n) => [span, n])) });
            el("div", "rest", box);
            slot.layer = box;
            slot.el.querySelector("canvas").after(box);
            box.addEventListener("pointerdown", () => { box.classList.add("is-selecting"); });
            await structure(slot, proxy).catch((err) => { if (err instanceof Stuck) throw err; });
        } else el("p", "unseen", slot.el).textContent = words[text.isMuch ? "tooMuch" : "noText"] || "";
        slot.hasText = !!slot.text;
        await links(slot, proxy);
        if (!isWanted()) throw new Gone();
        slot.spent = 0;
        drawMarks();
        tellDrawn(slot.i);
        if (slot.waiters) slot.waiters.forEach((run) => run());
        if (isShown(slot.i)) tellSoon("layout");
    }
    // The structure that a tagged file gives its text, for whoever hears it: headings, lists, tables, and what is said of a picture
    const ROLES = { Table: "table", TR: "row", TH: "columnheader", TD: "cell", L: "list", LI: "listitem", Note: "note", Link: "none", Formula: "math" };
    async function structure(slot, proxy) {
        const tree = await within(proxy.getStructTree(), { slot });
        if (!tree || !tree.children) return;
        let parts = 0;
        const add = (node, parent, depth) => {
            if (!node || ++parts > MOST_PARTS || depth > 40) return;
            if (node.type === "content") { const own = el("span", "", parent); own.setAttribute("aria-owns", String(node.id)); return; }
            const role = String(node.role || ""), own = el("span", "", parent), heading = /^H([1-6])?$/.exec(role);
            if (heading) { own.setAttribute("role", "heading"); own.setAttribute("aria-level", heading[1] || "2"); }
            else if (node.alt) { own.setAttribute("role", "img"); own.setAttribute("aria-label", String(node.alt).slice(0, 2000)); }
            else if (ROLES[role]) own.setAttribute("role", ROLES[role]);
            if (node.lang) own.lang = String(node.lang).slice(0, 40);
            if (!node.alt) (node.children || []).forEach((one) => add(one, own, depth + 1));
        };
        const box = el("div", "unseen");
        tree.children.forEach((one) => add(one, box, 0));
        if (parts <= MOST_PARTS) slot.el.append(box);
    }
    async function links(slot, proxy) {
        const list = (await within(proxy.getAnnotations({ intent: "display" }), { slot })).filter((one) => one.subtype === "Link" && one.rect && (one.url || one.dest || one.action)).slice(0, MOST_LINKS);
        if (!list.length) return;
        const box = el("div", "links"), base = proxy.getViewport({ scale: 1 });
        list.forEach((one) => {
            const href = one.url ? outside(one.url) : "";
            if (one.url && !href) return;
            const [a, b] = base.convertToViewportPoint(one.rect[0], one.rect[1]), [c, d] = base.convertToViewportPoint(one.rect[2], one.rect[3]);
            const [left, right] = [Math.min(a, c), Math.max(a, c)], [top, bottom] = [Math.min(b, d), Math.max(b, d)];
            const link = el("a", "", box);
            link.tabIndex = shown.includes(slot.i) ? 0 : -1;
            link.setAttribute("role", "link");
            link.setAttribute("aria-label", bare(String(one.overlaidText || "")).slice(0, 300) || href || words.link || "");
            if (href) link.title = href;
            Object.assign(link.style, { left: (left / base.width) * 100 + "%", top: (top / base.height) * 100 + "%", width: ((right - left) / base.width) * 100 + "%", height: ((bottom - top) / base.height) * 100 + "%" });
            const follow = (event) => {
                event.preventDefault();
                if (href) say({ t: "out", href });
                else if (one.dest) say({ t: "link", dest: keepDest(one.dest) });
                else if (one.action === "NextPage" || one.action === "PrevPage") turn(one.action === "NextPage" ? 1 : -1, "key");
                else if (one.action === "FirstPage" || one.action === "LastPage") say({ t: "link", page: one.action === "FirstPage" ? 1 : count });
            };
            link.addEventListener("click", follow);
            link.addEventListener("keydown", (event) => { if (event.key === "Enter") { event.stopPropagation(); follow(event); } });
        });
        slot.el.append(box);
    }
    // the places that links lead to stay in here, and the reader has their numbers
    const dests = [];
    const keepDest = (dest) => { dests.push(dest); return dests.length - 1; };
    async function placeOf(dest) {
        const found = typeof dest === "string" ? await within(doc.getDestination(dest), {}) : dest;
        if (!Array.isArray(found) || !found.length) return null;
        const [ref, how, ...more] = found;
        const i = ref && typeof ref === "object" ? await within(doc.getPageIndex(ref), {}) : Number(ref);
        if (!(Number.isInteger(i) && i >= 0 && i < count)) return null;
        const name = how && how.name, top = name === "XYZ" ? more[1] : /^FitB?H$/.test(name) ? more[0] : name === "FitR" ? more[3] : null;
        if (typeof top !== "number") return { i, y: 0 };
        const base = (await within(doc.getPage(i + 1), {})).getViewport({ scale: 1 });
        return { i, y: clamp(base.convertToViewportPoint(0, top)[1] / base.height, 0, 1) };
    }

    // ---- words: folding, finding, marks ----

    const plain = new Map();
    const plainOf = (letter) => { if (!plain.has(letter)) { if (plain.size > 20000) plain.clear(); plain.set(letter, letter.normalize("NFKD").replace(/[\u0300-\u036f\u0591-\u05c7\u064b-\u065f]/g, "").toLowerCase()); } return plain.get(letter); };
    // A text as it is compared: small letters without accents, one blank for many, words that a line breaks in one; and where each letter was
    function fold(str) {
        const out = [], map = [];
        let isBlank = true;
        for (let k = 0; k < str.length;) {
            const letter = String.fromCodePoint(str.codePointAt(k));
            if (letter === "\u00ad") { k += 1; continue; }
            if (letter === "-" && str[k + 1] === "\n" && k && /\p{L}/u.test(str[k - 1]) && /\p{Ll}/u.test(str[k + 2] || "")) { k += 2; continue; }
            if (/\s/.test(letter)) { if (!isBlank) { out.push(" "); map.push(k); } isBlank = true; k += letter.length; continue; }
            isBlank = false;
            for (const unit of plainOf(letter).split("")) { out.push(unit); map.push(k); }
            k += letter.length;
        }
        map.push(str.length);
        return { text: out.join(""), map };
    }
    const foldedOf = (text) => { text.folded = text.folded || fold(text.str); return text.folded; };
    // where some words are in the text of a page, as [start, end], from `from` of the folded text on
    function wordsIn(text, query, most) {
        const { text: all, map } = foldedOf(text), list = [];
        for (let at = all.indexOf(query); at >= 0 && list.length < most; at = all.indexOf(query, at + query.length)) list.push([map[at], map[at + query.length - 1] + 1]);
        return list;
    }
    const queryOf = (words) => fold(String(words || "").slice(0, 4000)).text.trim();
    // Where a mark is in its page: as it was noted when the same words are there, else the nearest place that has them
    function spanOf(text, mark) {
        const query = queryOf(mark.text);
        if (Number.isInteger(mark.start) && mark.end > mark.start && mark.end <= text.str.length && (!query || queryOf(text.str.slice(mark.start, mark.end)) === query)) return [mark.start, mark.end];
        if (!query) return null;
        let best = null, near = Infinity;
        wordsIn(text, query, 500).forEach((span) => { const far = Math.abs(text.yOf(pieceAt(text, span[0])) - (mark.y || 0)); if (far < near) { near = far; best = span; } });
        return best;
    }
    function rangeOf(slot, start, end) {
        const spot = (offset, isEnd) => {
            let n = pieceAt(slot.text, isEnd ? Math.max(start, offset - 1) : offset);
            while (n < slot.spans.length - 1 && !isEnd && !slot.spans[n].firstChild) n += 1;
            const node = slot.spans[n] && slot.spans[n].firstChild;
            return node && node.nodeType === 3 && node.isConnected ? [node, clamp(offset - slot.text.starts[n], 0, node.length)] : null;
        };
        const a = spot(start, false), b = spot(end, true);
        if (!a || !b) return null;
        const range = document.createRange();
        range.setStart(...a);
        range.setEnd(...b);
        return range;
    }
    let marks = [], finds = [], found = null, drawnMarks = [];
    function drawMarks() {
        if (!window.CSS || !CSS.highlights) return;
        const sets = {}, put = (name, range) => { if (range) (sets[name] = sets[name] || []).push(range); };
        drawnMarks = [];
        const each = (list, run) => list.forEach((mark) => { const slot = slots.get(mark.page - 1); if (!slot || !slot.text) return; const span = spanOf(slot.text, mark); const range = span && rangeOf(slot, ...span); if (range) run(mark, range); });
        each(marks, (mark, range) => { put(mark.color, range); if (mark.isNoted) put("noted", range); drawnMarks.push({ id: mark.id, range }); });
        each(finds, (mark, range) => put(found && found.page === mark.page && found.start === mark.start ? "found" : "find", range));
        Array.from(CSS.highlights.keys()).forEach((name) => { if (!sets[name]) CSS.highlights.delete(name); });
        Object.entries(sets).forEach(([name, list]) => { const one = new window.Highlight(...list); one.priority = name === "found" ? 3 : name === "find" ? 2 : 1; CSS.highlights.set(name, one); });
    }
    const markAt = (x, y) => drawnMarks.slice().reverse().find((one) => Array.from(one.range.getClientRects()).some((r) => x >= r.left - 2 && x <= r.right + 2 && y >= r.top && y <= r.bottom));
    const boxOfRange = (range) => { const list = Array.from(range.getClientRects()).filter((r) => r.width && r.height); if (!list.length) return null; return { left: Math.min(...list.map((r) => r.left)), right: Math.max(...list.map((r) => r.right)), top: Math.min(...list.map((r) => r.top)), bottom: Math.max(...list.map((r) => r.bottom)) }; };

    // What is selected, page by page: {page, start, end, text, y, x}
    function selected() {
        const now = window.getSelection();
        if (!now || !now.rangeCount || now.isCollapsed) return [];
        const range = now.getRangeAt(0), out = [];
        slots.forEach((slot) => {
            if (!slot.text || !range.intersectsNode(slot.layer)) return;
            const offsetOf = (node, offset, isEnd) => {
                if (!slot.layer.contains(node)) return isEnd ? slot.text.str.length : 0;
                const span = (node.nodeType === 3 ? node.parentElement : node).closest(".text span:not(.markedContent)");
                if (span && slot.numbers.has(span)) return slot.text.starts[slot.numbers.get(span)] + (node.nodeType === 3 ? offset : offset ? span.textContent.length : 0);
                // between the pieces: the first after it
                const after = document.createRange();
                after.setStart(node, offset);
                const n = slot.spans.findIndex((one) => one.isConnected && after.comparePoint(one, 0) >= 0);
                return n < 0 ? slot.text.str.length : slot.text.starts[n];
            };
            let start = offsetOf(range.startContainer, range.startOffset, false), end = offsetOf(range.endContainer, range.endOffset, true);
            while (start < end && /\s/.test(slot.text.str[start])) start += 1;
            while (end > start && /\s/.test(slot.text.str[end - 1])) end -= 1;
            if (end <= start) return;
            const made = rangeOf(slot, start, end), rect = made && boxOfRange(made), page = slot.el.getBoundingClientRect();
            if (!rect) return;
            out.push({ page: slot.i + 1, start, end, text: slot.text.str.slice(start, end).slice(0, 20000), rect, y: clamp((rect.top - page.top) / page.height, 0, 1), x: clamp((rect.left - page.left) / page.width, 0, 1) });
        });
        return out.sort((a, b) => a.page - b.page);
    }
    // The place in the words that is nearest to a point of the window: {node, offset}
    function wordsAt(x, y) {
        let best = null, least = Infinity;
        slots.forEach((slot) => {
            if (!slot.layer) return;
            const page = slot.el.getBoundingClientRect();
            if (page.bottom < -200 || page.top > main.clientHeight + 200) return;
            slot.spans.forEach((span) => {
                if (!span.firstChild || !span.isConnected) return;
                const box = span.getBoundingClientRect(), far = Math.hypot(Math.max(box.left - x, 0, x - box.right), 3 * Math.max(box.top - y, 0, y - box.bottom));
                if (box.width && far < least) { least = far; best = { span, box }; }
            });
        });
        if (!best) return null;
        const { span, box } = best, node = span.firstChild, inX = clamp(x, box.left + 0.5, Math.max(box.left + 0.5, box.right - 0.5)), inY = clamp(y, box.top + 1, Math.max(box.top + 1, box.bottom - 1));
        const at = document.caretPositionFromPoint ? document.caretPositionFromPoint(inX, inY) : null, range = at || !document.caretRangeFromPoint ? null : document.caretRangeFromPoint(inX, inY);
        const found = at ? { node: at.offsetNode, offset: at.offset } : range ? { node: range.startContainer, offset: range.startOffset } : null;
        return found && found.node === node ? found : { node, offset: x > (box.left + box.right) / 2 ? node.length : 0 };
    }
    // A selection that the mouse begins beside the words: a browser begins none there, or one from the page's first word. {x, y, start, at, timer}
    let dragged = null;
    function onDrag(event) {
        if (!dragged) return;
        dragged.at = { x: event.clientX, y: event.clientY };
        if (!dragged.start) {
            if (Math.hypot(event.clientX - dragged.x, event.clientY - dragged.y) < 4) return;
            dragged.start = wordsAt(dragged.x, dragged.y);
            if (!dragged.start) { dragged = null; return; }
            // past the edge of the window it goes on
            dragged.timer = window.setInterval(() => { const { y } = dragged.at, more = y < 0 ? y : y > main.clientHeight ? y - main.clientHeight : 0; if (more && !isPaged()) { person = Date.now(); main.scrollBy(0, clamp(more, -60, 60)); extend(); } }, 50);
        }
        extend();
    }
    function extend() {
        const { start, at } = dragged, end = wordsAt(at.x, at.y);
        if (end && start.node.isConnected) window.getSelection().setBaseAndExtent(start.node, start.offset, end.node, end.offset);
    }
    function endDrag() { if (dragged) window.clearInterval(dragged.timer); dragged = null; }
    let hadSelection = false, isDown = false, selecting = 0;
    function onSelection() {
        window.clearTimeout(selecting);
        // the rest of a page is put behind the piece that the pointer is in, so that a selection does not run on to its end
        const now = window.getSelection();
        if (isDown && now && now.focusNode) {
            const layer = now.focusNode.parentElement && now.focusNode.parentElement.closest(".text"), rest = layer && layer.querySelector(".rest");
            const piece = rest && now.focusNode.parentElement.closest(".text span:not(.markedContent)");
            if (piece && layer.classList.contains("is-selecting")) { const isBack = now.anchorNode.compareDocumentPosition(now.focusNode) & Node.DOCUMENT_POSITION_PRECEDING; if (isBack ? piece.previousSibling !== rest : piece.nextSibling !== rest) { if (isBack) piece.before(rest); else piece.after(rest); } }
        }
        selecting = window.setTimeout(() => {
            if (isDown) return;
            const list = selected();
            if (!list.length && !hadSelection) return;
            hadSelection = list.length > 0;
            say({ t: "select", list: list.slice(0, 5) });
        }, 180);
    }

    // The whole file, a page at a time, and never while a page waits to be drawn. An answer comes after a moment or `limit` places.
    let searching = 0;
    async function search({ id, query, after, limit }) {
        const mine = ++searching, begin = Date.now(), wanted = queryOf(query), list = [];
        let i = after ? after.i : 0, skip = after ? after.n : 0, silent = 0, unread = 0;
        const isWanted = () => mine === searching;
        for (; wanted && i < count && list.length < limit && Date.now() - begin < 1200; i++) {
            while (isAtWork && isWanted()) await wait(30);
            if (!isWanted() || isOver) return;
            if (!doc) { await wait(100); i -= 1; continue; }
            let text = null;
            tellWorkers(i);
            try { text = await textOf(i, isWanted); } catch (err) {
                if (!isWanted()) return;
                if (err instanceof Stuck) { isAtWork = true; try { await restart(-1); } catch (none) { return; } finally { isAtWork = false; } }
                unread += 1;
            }
            if (!text) continue;
            if (text.isMuch) unread += 1; else if (!/\S/.test(text.str)) silent += 1;
            const places = wordsIn(text, wanted, 2000);
            const around = (from, to) => text.str.slice(Math.max(0, from), Math.max(0, to)).replace(/\s+/g, " ");
            let rest = -1;
            for (let n = skip; n < places.length; n++) {
                if (list.length >= limit) { rest = n; break; }
                const [start, end] = places[n];
                list.push({ page: i + 1, start, end, y: text.yOf(pieceAt(text, start)), before: around(start - 50, start), words: around(start, end).slice(0, 300), after: around(end, end + 50) });
            }
            skip = Math.max(0, rest);
            if (rest >= 0) break;
            await wait(0);
        }
        if (isWanted()) say({ t: "found", id, list, after: wanted && i < count ? { i, n: skip } : null, read: Math.min(i, count), silent, unread });
        pump();
    }

    // ---- where the person is, and going elsewhere ----

    let settling = 0, lastWhy = "layout", lastHow = "";
    function place() {
        const { i, x, y } = read(), r = rowOf(i), box = boxOf(i);
        const bottom = main.scrollTop + main.clientHeight, end = r >= rows - 1 || (!isPaged() && rowAt(bottom + origin) >= rows - 1) ? boxOf(count - 1) : null;
        // the last part of the window that is seen, for what is marked on it
        const till = pointAt(0, main.clientHeight - 1), last = isPaged() ? Math.max(...pagesOf(r)) : till.i, slot = slots.get(i);
        const place = { page: i + 1, y: y < 0.002 ? 0 : y, x, count, upper: clamp((main.scrollTop + main.clientHeight / 3 - box.top) / box.height, 0, 1), until: isPaged() && heightOf(r) <= main.clientHeight ? { page: last + 2, y: 0 } : { page: last + 1, y: clamp(till.y, 0, 1) },
            isEnd: !!end && end.top + end.height <= bottom + 2, percent: Math.round((scales[r] / POINT) * 100), text: "", hasText: slot && slot.hasText !== undefined ? slot.hasText : null };
        if (slot && slot.text) { let n = 0; while (n < slot.text.starts.length - 1 && slot.text.yOf(n) < y - 0.001) n += 1; place.text = bare(slot.text.str.slice(slot.text.starts[n], slot.text.starts[n] + 400)).slice(0, 80); }
        return place;
    }
    // Told once the pages rest, by the last thing that moved them
    let told = "";
    function tellSoon(why, how) {
        if (why !== "layout") { lastWhy = why; lastHow = how || ""; }
        window.clearTimeout(settling);
        settling = window.setTimeout(() => {
            settling = 0;
            if (!rows || isOver) return;
            const now = place(), text = JSON.stringify(now), why = lastWhy;
            resting = true;
            pump();
            lastWhy = "layout";
            if (text === told) return;
            // its words come after its picture, at the same place
            const isSame = told && ["page", "y", "x"].every((name) => JSON.parse(told)[name] === now[name]);
            told = text;
            say(Object.assign({ t: "place", reason: isSame ? "words" : why, how: lastHow }, now));
        }, 140);
    }
    const isTextThere = (slot) => slot.isTexted && (slot.text || slot.hasText === false) ? Promise.resolve() : Promise.race([new Promise((resolve) => { (slot.waiters = slot.waiters || []).push(resolve); }), wait(4000)]);
    let going = 0;
    async function go(at, reason, id) {
        const mine = ++going, height = main.clientHeight;
        let how = "same", i = -1, y = 0;
        const answer = (said) => { if (id) say({ t: "went", id, how: mine === going ? said : "" }); };
        try {
            if (at.dest !== undefined) { const to = await placeOf(dests[at.dest]); if (mine !== going) return answer(""); if (!to) return answer("none"); ({ i, y } = to); }
            else if (at.edge) i = at.edge === "end" ? count - 1 : 0;
            else if (at.share !== undefined) { const whole = clamp(at.share, 0, 1) * count; i = Math.min(count - 1, Math.floor(whole)); y = at.share >= 1 ? 1 : whole - i; }
            else { i = clamp(Math.round(at.page) - 1, 0, count - 1); y = clamp(Number(at.y) || 0, 0, 1); }
            // in a file that is another by now, by its words: first at the page and then around it
            if (at.isChanged && queryOf(at.text)) {
                how = "none";
                const query = queryOf(at.text), begin = Date.now();
                for (let far = 0; far < 60 && how === "none" && Date.now() - begin < 6000; far++) {
                    for (const one of far ? [i + far, i - far] : [i]) {
                        if (one < 0 || one >= count) continue;
                        const text = await textOf(one, () => mine === going).catch(() => null);
                        if (mine !== going) return answer("");
                        const spans = text ? wordsIn(text, query, 1) : [];
                        if (spans.length) { i = one; y = text.yOf(pieceAt(text, spans[0][0])); how = "text"; break; }
                    }
                }
                if (how === "none") return answer("none");
            }
        } catch (err) { return answer("none"); }
        told = "";
        aimed = i;
        const isMark = at.start !== undefined && at.end > at.start, x = Number(at.x) || 0;
        putPoint({ i, y, x: isMark ? 0 : x }, 0, isMark || at.dest !== undefined ? Math.min(edge() + (isMark ? height * 0.25 : 0), height) : edge());
        // a place near the end of the file cannot be at the window's top, and is the place all the same
        if (at.edge === "end" || at.share >= 1) scrollTo(isPaged() ? 1e9 : tops[rows], undefined);
        else if (!isMark) hold({ i, x, y });
        refresh();
        tellSoon(reason, "go");
        // some words stand where they can be read, also in a page that is wider than the window
        if (isMark && slots.has(i)) {
            const slot = slots.get(i);
            await isTextThere(slot);
            const span = mine === going && slot.text && spanOf(slot.text, at), range = span && rangeOf(slot, ...span), rect = range && boxOfRange(range);
            if (rect && mine === going) {
                const isOut = rect.top < 20 || rect.bottom > height - 20, isBeside = rect.left < 8 || rect.right > main.clientWidth - 8;
                if (isOut || isBeside) { scrollTo(main.scrollTop + (isPaged() ? 0 : origin) + (isOut ? rect.top - height * 0.3 : 0), main.scrollLeft + (isBeside ? rect.left - main.clientWidth * 0.2 : 0)); refresh(); tellSoon(reason, "go"); }
                drawMarks();
            }
        }
        answer(how);
    }
    function goRow(r, isEnd, how) {
        told = "";
        now = r;
        aimed = -1;
        held = null;
        sizeStrip();
        scrollTo(isEnd ? 1e9 : 0, Math.max(0, (strip.offsetWidth - main.clientWidth) / 2));
        slots.forEach((slot) => { if (rowOf(slot.i) === r) putPage(slot); });
        refresh();
        tellSoon("turn", how);
    }
    // A screen on or back; a page, where all of one is seen
    function turn(by, how) {
        if (!rows) return;
        going += 1;
        const height = main.clientHeight, screen = height - Math.min(60, height * 0.1);
        if (isPaged()) {
            const most = main.scrollHeight - height;
            if (by > 0 ? main.scrollTop < most - 2 : main.scrollTop > 2) { scrollTo(main.scrollTop + by * screen, undefined, true); tellSoon("turn", how); return; }
            if (now + by < 0 || now + by >= rows) { if (by > 0) say({ t: "end" }); return; }
            goRow(now + by, by < 0, how);
            return;
        }
        const top = main.scrollTop + origin, r = rowAt(top + edge() + 4);
        if (by > 0 && top >= tops[rows] - height - 2) { say({ t: "end" }); return; }
        const isWhole = heightOf(r) <= height;
        // from the middle of a page back to its top first
        const to = !isWhole ? top + by * screen : by > 0 ? tops[Math.min(rows - 1, r + 1)] - edge() : tops[Math.max(0, top - tops[r] + edge() > 4 ? r : r - 1)] - edge();
        scrollTo(to, undefined, true);
        tellSoon("turn", how);
    }
    function setZoom(zoom, cx, cy) {
        zoom = Math.round(clamp(zoom, 25, 500));
        if (view.fit === "zoom" && view.zoom === zoom) return;
        relayout(() => { view = Object.assign({}, view, { fit: "zoom", zoom }); }, { cx: cx === undefined ? main.clientWidth / 2 : cx, cy: cy === undefined ? edge() : cy });
        say({ t: "zoom", zoom });
        tellSoon("layout");
    }
    const percent = () => (scales[rowAt(main.scrollTop + origin + edge() + 4)] / POINT) * 100;
    function setView(next) {
        const isFirst = !view, was = view;
        view = next;
        main.style.setProperty("--ground", view.colors.ground);
        main.classList.toggle("dim", view.paper === "dim");
        main.classList.toggle("invert", view.paper === "invert");
        looks.replaceSync(Object.entries(view.colors.marks).map(([name, color]) => "::highlight(" + name + "){background-color:" + color + "}").join("") +
            "::highlight(find){background-color:" + view.colors.find + "}::highlight(found){background-color:" + view.colors.found + "a0}::highlight(noted){text-decoration:underline dotted 2px #1b1b1b}");
        main.style.overflow = view.isPaged && view.fit === "page" ? "hidden" : "auto";
        if (isFirst || !rows) return;
        if (["isPaged", "columns", "fit", "zoom"].some((name) => was[name] !== view[name])) { view = was; relayout(() => { view = next; }); told = ""; tellSoon("layout"); }
    }

    // ---- the person ----

    let person = 0;
    const isWide = () => main.scrollWidth > main.clientWidth + 2;
    const linkOf = (target) => (target && target.closest ? target.closest(".links a, .said button") : null);
    function onKey(event) {
        if (event.defaultPrevented || event.isComposing) return;
        const { key } = event, plain = !event.ctrlKey && !event.metaKey && !event.altKey, aside = view && view.isRtl ? -1 : 1;
        if (plain && rows && !(event.shiftKey && /^Arrow/.test(key)) && !(linkOf(event.target) && key === " ")) {
            const by = { ArrowRight: aside, ArrowLeft: -aside, PageDown: 1, PageUp: -1, " ": event.shiftKey ? -1 : 1 }[key];
            if (/^Arrow(Left|Right)$/.test(key) && isWide()) {
                const to = key === "ArrowRight" ? 1 : -1, most = main.scrollWidth - main.clientWidth;
                if (to > 0 ? main.scrollLeft < most - 2 : main.scrollLeft > 2) { event.preventDefault(); main.scrollBy({ left: to * main.clientWidth * 0.4, behavior: view.isMoving ? "smooth" : "instant" }); return; }
            }
            if (by) { event.preventDefault(); turn(by, "key"); return; }
            if (/^Arrow(Up|Down)$/.test(key)) {
                event.preventDefault();
                const to = key === "ArrowDown" ? 1 : -1;
                if (isPaged() && main.scrollHeight <= main.clientHeight + 2) turn(to, "key"); else { person = Date.now(); main.scrollBy({ top: to * 60, behavior: "instant" }); }
                return;
            }
            if (key === "Home" || key === "End") { event.preventDefault(); const at = place(); go({ page: at.page, y: key === "Home" ? 0 : Math.max(0, 1 - main.clientHeight / boxOf(at.page - 1).height) }, "go"); return; }
        }
        const isOurs = plain ? /^([bcfs+\-=/]|Escape)$/i.test(key) : /^(f|Home|End)$/i.test(key) && !event.altKey;
        if (!isOurs) return;
        event.preventDefault();
        say({ t: "key", key, ctrlKey: event.ctrlKey || event.metaKey, shiftKey: event.shiftKey });
    }
    let down = null, tapping = 0;
    function onDown(event) {
        person = Date.now();
        if (event.button) return;
        isDown = true;
        down = { x: event.clientX, y: event.clientY, at: Date.now(), isTouch: event.pointerType === "touch", hadSelection, isWide: isWide(), left: main.scrollLeft };
        endDrag();
        const { target } = event, isOnWords = target.closest && target.closest(".text span:not(.markedContent), .links a, .said");
        if (event.pointerType === "touch" || event.shiftKey || isOnWords || event.clientX >= main.clientWidth || event.clientY >= main.clientHeight) return;
        dragged = { x: event.clientX, y: event.clientY, start: null, at: null, timer: 0 };
        document.querySelectorAll(".is-selecting").forEach((one) => one.classList.remove("is-selecting"));
        main.setPointerCapture(event.pointerId);
    }
    function onUp(event) {
        const was = down;
        isDown = false;
        down = null;
        endDrag();
        document.querySelectorAll(".is-selecting").forEach((one) => one.classList.remove("is-selecting"));
        onSelection();
        if (!was || event.type === "pointercancel" || pinch) return;
        const dx = event.clientX - was.x, dy = event.clientY - was.y;
        // A swipe turns a page that is seen across; in one that is wider it only moves the page
        if (was.isTouch && isPaged() && !was.isWide && Math.abs(dx) > 50 && Math.abs(dx) > 2 * Math.abs(dy) && !selected().length) { turn((dx < 0 ? 1 : -1) * (view.isRtl ? -1 : 1), "swipe"); return; }
        if (Math.hypot(dx, dy) > 8 || Date.now() - was.at > 500 || linkOf(event.target) || was.hadSelection || selected().length) return;
        const mark = markAt(event.clientX, event.clientY);
        if (mark) { say({ t: "mark", id: mark.id, rect: boxOfRange(mark.range) }); return; }
        const tap = () => say({ t: "tap", x: event.clientX / main.clientWidth, isTouch: was.isTouch });
        if (!was.isTouch) { tap(); return; }
        if (tapping) {
            window.clearTimeout(tapping);
            tapping = 0;
            // twice: twice as large there, and back again
            if (view.fit === "zoom" && isWide()) relayout(() => { view = Object.assign({}, view, { fit: "width" }); say({ t: "zoom", zoom: 0 }); }, { cx: 0, cy: event.clientY });
            else setZoom(percent() * 2, event.clientX, event.clientY);
            return;
        }
        tapping = window.setTimeout(() => { tapping = 0; tap(); }, 280);
    }
    // Two fingers: the strip is drawn larger as it is, and laid out so once they are gone
    let pinch = null;
    const between = (touches) => ({ far: Math.hypot(touches[0].clientX - touches[1].clientX, touches[0].clientY - touches[1].clientY), x: (touches[0].clientX + touches[1].clientX) / 2, y: (touches[0].clientY + touches[1].clientY) / 2 });
    function onTouch(event) {
        if (event.touches.length === 2 && rows) {
            const at = between(event.touches);
            if (event.cancelable) event.preventDefault();
            if (!pinch) { pinch = { far: Math.max(10, at.far), zoom: percent(), x: at.x, y: at.y, scale: 1 }; strip.style.transformOrigin = main.scrollLeft + at.x + "px " + (main.scrollTop + at.y) + "px"; }
            pinch.scale = clamp(at.far / pinch.far, 25 / pinch.zoom, 500 / pinch.zoom);
            strip.style.transform = "scale(" + pinch.scale + ")";
        } else if (pinch && event.type !== "touchmove" && event.touches.length < 2) {
            const { zoom, scale, x, y } = pinch;
            strip.style.transform = "";
            window.setTimeout(() => { pinch = null; }, 50);
            if (Math.abs(scale - 1) > 0.02) setZoom(zoom * scale, x, y);
        }
    }
    let pushed = 0, pushedAt = 0, turnedAt = 0;
    function onWheel(event) {
        person = Date.now();
        if (!rows) return;
        if (event.ctrlKey || event.metaKey) { event.preventDefault(); setZoom(percent() * Math.exp(-clamp(event.deltaY * (event.deltaMode ? 20 : 1), -60, 60) / 250), event.clientX, event.clientY); return; }
        if (!isPaged()) return;
        // in pages the wheel turns, once for one push, where there is nothing more to move
        const long = event.deltaY, time = Date.now(), most = main.scrollHeight - main.clientHeight;
        if (Math.abs(event.deltaX) > Math.abs(long) && isWide()) return;
        if (most > 2 && (long > 0 ? main.scrollTop < most - 2 : main.scrollTop > 2)) { pushed = 0; pushedAt = time; return; }
        event.preventDefault();
        if (time - pushedAt > 250) pushed = 0;
        pushedAt = time;
        pushed += event.deltaMode ? long * 20 : long;
        if (Math.abs(pushed) < (most > 2 ? 260 : 40) || time - turnedAt < 280) return;
        turnedAt = time;
        turn(pushed > 0 ? 1 : -1, "wheel");
        pushed = 0;
    }
    function listen() {
        const on = (target, type, run, more) => target.addEventListener(type, run, Object.assign({ capture: true }, more));
        on(document, "keydown", (event) => { person = Date.now(); onKey(event); });
        on(document, "pointerdown", onDown);
        on(document, "pointermove", onDrag);
        on(document, "mousedown", (event) => { if (!dragged) return; event.preventDefault(); window.getSelection().removeAllRanges(); window.focus(); main.focus({ preventScroll: true }); });
        on(document, "pointerup", onUp);
        on(document, "pointercancel", onUp);
        on(document, "selectionchange", onSelection);
        on(document, "dragstart", (event) => event.preventDefault());
        ["touchstart", "touchmove", "touchend", "touchcancel"].forEach((type) => on(main, type, onTouch, { passive: false }));
        on(window, "wheel", onWheel, { passive: false });
        // as it is in the file, or not at all where the file says so
        on(document, "copy", (event) => {
            const list = selected();
            if (!list.length) return;
            event.preventDefault();
            if (canCopy) event.clipboardData.setData("text/plain", list.map((one) => one.text).join("\n")); else say({ t: "noCopy" });
        });
        let frame = 0;
        on(main, "scroll", () => {
            // what the browser does as the window changes is made good by relayout
            if (!rows || !isMeasured()) return;
            resting = false;
            const was = held, isOwn = read() === was || (Date.now() - ownScroll < 700 && person <= ownScroll);
            if (!frame) frame = window.requestAnimationFrame(() => {
                frame = 0;
                const is = main.scrollTop;
                // near the end of the strip it is moved on
                if (!isPaged() && !isOwn && tops[rows] > MOST_STRIP && ((is < 1e5 && origin > 0) || (is > MOST_STRIP - 1e5 && origin + MOST_STRIP < tops[rows]))) { scrollTo(is + origin, undefined); slots.forEach(putPage); }
                refresh();
            });
            if (isOwn) tellSoon("layout"); else { going += 1; tellSoon("turn", "scroll"); }
        });
        new window.ResizeObserver(() => {
            // not shown at all: the place stays, and is taken again when it is
            if (!main.offsetWidth || !main.offsetHeight) { isAway = true; return; }
            if (!rows || pinch) return;
            relayout();
            isAway = false;
            told = "";
            tellSoon("layout");
        }).observe(main);
        document.addEventListener("visibilitychange", () => pump());
        // the pages have the focus when the frame has, so that Tab goes on to their links
        window.addEventListener("focus", () => { if (document.activeElement === document.body && window.getSelection().isCollapsed) main.focus({ preventScroll: true }); });
    }

    // ---- opening ----

    let labels = null, canCopy = true;
    async function code(data) {
        ({ words } = data);
        limits = Object.assign(limits, data.limits);
        sources = { worker: data.worker, renderer: data.renderer };
        await new Promise((resolve, reject) => {
            const script = document.createElement("script"), done = "moquiPdf" + Math.random().toString(36).slice(2);
            window[done] = resolve;
            script.type = "module";
            script.nonce = nonce;
            // a policy lets no script be asked for from here; one that is written with the nonce runs
            script.textContent = data.main + "\n;window[" + JSON.stringify(done) + "]();";
            script.addEventListener("error", reject);
            document.head.append(script);
            window.setTimeout(() => reject(new Error("the script did not run")), 30000);
        });
        lib = window.pdfjsLib;
    }
    async function open(data) {
        file = { length: data.length, first: data.first, hasFonts: await hasSystemFonts() };
        setView(data.view);
        try { await openDocument(); } catch (err) {
            if (isGone(err)) return;
            console.warn("m-book-reader: the file was not opened", err);
            fail(err instanceof Stuck ? "complicated" : err instanceof RangeError || /allocat|memory/i.test(String(err)) ? "tooLarge" : err && err.name === "PasswordException" ? "encrypted" : "damaged");
            return;
        }
        count = clamp(Math.floor(doc.numPages) || 0, 0, 100000);
        if (!count) { fail("damaged"); return; }
        const quiet = (promise) => within(promise, {}).catch(() => null);
        const [{ info } = {}, named, likes, permits] = [await quiet(doc.getMetadata()) || {}, await quiet(doc.getPageLabels()), await quiet(doc.getViewerPreferences()), await quiet(doc.getPermissions())];
        labels = Array.isArray(named) ? named.slice(0, count).map((one) => String(one).slice(0, 40)) : null;
        if (labels && labels.every((one, i) => one === String(i + 1))) labels = null;
        canCopy = !permits || Array.from(permits).includes(lib.PermissionFlag.COPY);
        view.isRtl = !!likes && likes.Direction === "R2L";
        try {
            const first = (await within(doc.getPage(1), {})).getViewport({ scale: 1 });
            if (first.width > 0 && first.height > 0 && Number.isFinite(first.width * first.height)) usual = { w: first.width, h: first.height };
        } catch (err) { /* it is said in its place */ }
        wide = new Float64Array(count).fill(usual.w);
        high = new Float64Array(count).fill(usual.h);
        known = new Uint8Array(count);
        say({ t: "opened", count, labels, canCopy, isRtl: view.isRtl, title: info && typeof info.Title === "string" ? info.Title.slice(0, 300) : "", print: String((doc.fingerprints || [])[0] || "").slice(0, 100) });
    }
    function begin(data) {
        const { isRtl } = view;
        (data.ended || []).forEach((page) => bad.set(page - 1, "ended"));
        marks = data.marks;
        setView(data.view);
        view.isRtl = isRtl;
        measure();
        sizeStrip();
        listen();
        go(data.at || { edge: "start" }, "layout", data.id).then(() => contents()).catch((err) => console.warn("m-book-reader", err));
    }
    // The outline as lines {label, depth, dest | href}, and then the pages that they lead to, in steps
    async function contents() {
        const outline = await within(doc.getOutline(), {}).catch(() => null), lines = [], open = [{ list: outline || [], n: 0 }];
        while (open.length && lines.length < 5000) {
            const now = open[open.length - 1];
            if (now.n >= now.list.length) { open.pop(); continue; }
            const one = now.list[now.n++], href = one.url ? outside(one.url) : "";
            lines.push({ label: bare(String(one.title || "").slice(0, 400)), depth: open.length - 1, dest: one.dest ? keepDest(one.dest) : null, href });
            if (one.items && one.items.length && open.length < 20) open.push({ list: one.items, n: 0 });
        }
        if (!lines.length) return;
        say({ t: "contents", list: lines });
        for (let n = 0; n < Math.min(lines.length, 600) && !isOver; n++) {
            while (isAtWork) await wait(50);
            if (!doc) return;
            const to = lines[n].dest === null ? null : await placeOf(dests[lines[n].dest]).catch(() => null);
            if (to) Object.assign(lines[n], { page: to.i + 1, y: to.y });
        }
        say({ t: "contents", list: lines });
    }

    window.addEventListener("message", function onPort(event) {
        if (port || event.source !== window.parent || !event.data || event.data.t !== "port" || !event.ports[0]) return;
        window.removeEventListener("message", onPort);
        port = event.ports[0];
        document.body.append(main);
        let ready = null;
        port.onmessage = ({ data }) => {
            if (data.t === "alive") say({ t: "alive", n: data.n });
            else if (isOver) return;
            else if (data.t === "code") { ready = code(data); ready.catch((err) => { console.warn("m-book-reader", err); fail("unsupported"); }); }
            else if (data.t === "open") ready.then(() => open(data)).catch((err) => { console.warn("m-book-reader", err); fail("damaged"); });
            else if (data.t === "range") {
                const own = Array.from(ranges).find(([key]) => key.startsWith(data.begin + "-"));
                if (!own || !transport) return;
                ranges.delete(own[0]);
                missing -= 1;
                transport.onDataRange(data.begin, data.bytes);
            } else if (data.t === "file") { const one = files.get(data.id); if (!one) return; files.delete(data.id); missing -= 1; if (data.bytes) one.resolve(new Uint8Array(data.bytes)); else one.reject(new Error("no " + one.name)); }
            else if (data.t === "password") { if (askPassword) askPassword(data.text); }
            else if (data.t === "begin") begin(data);
            else if (!rows) return;
            else if (data.t === "may") { const run = allowed.get(data.page - 1); allowed.delete(data.page - 1); if (run) run(); }
            else if (data.t === "view") { const { isRtl } = view; setView(Object.assign({}, data.view, { isRtl })); }
            else if (data.t === "go") go(data.at, data.reason, data.id);
            else if (data.t === "turn") turn(data.by, data.how || "button");
            else if (data.t === "marks") { marks = data.list; drawMarks(); }
            else if (data.t === "finds") { finds = data.list; ({ found } = data); drawMarks(); }
            else if (data.t === "unselect") window.getSelection().removeAllRanges();
            else if (data.t === "anyway") anyway(data.page - 1);
            else if (data.t === "search") search(data).catch((err) => { console.warn("m-book-reader", err); say({ t: "found", id: data.id, list: [], after: null, read: 0, silent: 0, unread: 0, isFailed: true }); });
            else if (data.t === "stop") searching += 1;
        };
        say({ t: "ready" });
    });
})();
