/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

/*
 * One page of an e-book's spine (a chapter, usually), laid out as screens of columns or as one long text. It runs inside the
 * frame that js/WebrootBookFrame.js makes: an opaque origin, with a policy that lets it load only the bytes it is given. The
 * page is a stranger's, cleaned by the server (docs/interfaces/Books.md), and becomes this frame's document whole, so that
 * the steps of a position (EPUB CFI) are those of the book. Nothing is put into it but behind its body.
 *
 * It takes a port once, from the document around it. m-book-reader (js/WebrootBookReader.js) sends over it
 *   show {page: {text, isDrawing, path, base, language, ids}, view, at, marks}   what to show, once
 *   view {view}   go {at, reason}   turn {by, reason}   marks {kind, list}   member {id, text | bytes, contentType}   unselect
 * and is told
 *   ready   need {id, path, what, isLater}   size {width, height} (of a fixed page)   laid {ms}   place {...}   edge {by}
 *   link {path, fragment}   note {text, path, fragment}   out {href}   select {cfi, text, rect}   mark {id, rect}
 *   tap {x, isTouch}   key {key, ctrlKey, shiftKey}   failed {why}
 * at, a place to go to: {cfi, text, fragment, share, edge}, the first that is found, in that order.
 *
 * An id in a book may be the name of anything in the window, so no global is used here by its bare name but those of the
 * language and of the browser itself.
 */
(function () {
    "use strict";
    const Foliate = window.Foliate;
    const REST = 180;
    let port = null;
    const say = (message) => { if (port) port.postMessage(message); };
    // no policy covers WebRTC in every browser
    ["RTCPeerConnection", "webkitRTCPeerConnection", "RTCDataChannel"].forEach((name) => { try { window[name] = undefined; } catch (err) { /* it stays */ } });

    let page = null, view = null;
    // how the text is laid out: axis y, x (columns to the right) or -x (to the left), the size of a screen along it, and of all
    let laid = null;
    let nodes = [], places = [];
    // where the person is: a node and an offset in its text, which stays the place when the layout changes
    let anchor = null;
    let ownScroll = 0, isMoving = false;
    const sheet = new window.CSSStyleSheet();

    // ---- the files of the book, by the reader ----

    let lastNeed = 0;
    const needs = new Map(), members = new Map();
    // {text} or {bytes, contentType}, or null for one that is not there
    const member = (path, what, isLater) => {
        if (!members.has(path)) members.set(path, new Promise((resolve) => {
            const id = ++lastNeed;
            needs.set(id, resolve);
            say({ t: "need", id, path, what, isLater: !!isLater });
        }));
        return members.get(path);
    };
    const urls = new Map();
    const blobUrl = async (path, what, isLater) => {
        const found = await member(path, what, isLater);
        if (!urls.has(path)) urls.set(path, found && found.bytes ? URL.createObjectURL(new Blob([found.bytes], { type: found.contentType })) : "");
        return urls.get(path);
    };
    // "book:<path>#<fragment>" as [path, fragment], each decoded, or null
    const memberOf = (href) => {
        const at = /^book:([^#]*)(?:#(.*))?$/.exec(href || "");
        try { return at ? [decodeURIComponent(at[1]), at[2] ? decodeURIComponent(at[2]) : ""] : null; } catch (err) { return null; }
    };

    // ---- the styles of the book ----

    const IMPORT = /@import url\("(book:[^"]*)"\)([^;]*);/g, URLS = /url\("(book:[^"]*)"\)/g;
    // A size in px or pt grows with the reader's, as one in em does by itself
    const growing = (css) => css.replace(/(font(?:-size)?\s*:[^;{}]*?)(\d*\.?\d+)(px|pt)\b/g, (all, before, size, unit) => before + "calc(" + size + unit + "*var(--m-book-size,1))");
    async function sheetText(text, seen) {
        const parts = [];
        let last = 0;
        for (const found of text.matchAll(IMPORT)) {
            parts.push(text.slice(last, found.index));
            last = found.index + found[0].length;
            const path = memberOf(found[1]);
            if (!path || seen.includes(path[0]) || seen.length > 8) continue;
            const other = await member(path[0], "style");
            if (!other || !other.text) continue;
            const inner = await sheetText(other.text, seen.concat(path[0])), media = found[2].trim();
            parts.push(media && !/^(layer|supports)/i.test(media) ? "@media " + media + "{" + inner + "}" : inner);
        }
        return parts.join("") + text.slice(last);
    }
    // Each sheet of the page as a style element in its place. The pictures and fonts it names are waited for a moment; those that
    // come later are put in then.
    async function styles(root) {
        const list = [];
        for (const el of root.querySelectorAll("link, style")) {
            const isLink = el.localName === "link";
            const at = isLink ? memberOf(el.getAttribute("href")) : null;
            if (isLink && (!at || /alternate/i.test(el.getAttribute("rel")))) continue;
            const own = root.ownerDocument.createElementNS("http://www.w3.org/1999/xhtml", "style");
            if (el.getAttribute("media")) own.setAttribute("media", el.getAttribute("media"));
            if (el.id) own.id = el.id;
            list.push({ own, text: isLink ? member(at[0], "style").then((found) => (found && found.text) || "") : Promise.resolve(el.textContent), path: at ? at[0] : page.path });
            el.replaceWith(own);
        }
        for (const one of list) one.text = growing(await sheetText(await one.text, [one.path]));
        const wanted = new Set(list.flatMap((one) => Array.from(one.text.matchAll(URLS), (found) => found[1])));
        const fill = () => list.forEach((one) => {
            one.own.textContent = one.text.replace(URLS, (all, href) => 'url("' + (urls.get((memberOf(href) || [""])[0]) || "data:,") + '")');
        });
        const all = Promise.all(Array.from(wanted, (href) => { const at = memberOf(href); return at ? blobUrl(at[0], "part") : null; }));
        let isAll = false;
        await Promise.race([all.then(() => { isAll = true; }), new Promise((resolve) => window.setTimeout(resolve, 800))]);
        fill();
        if (!isAll) all.then(() => { fill(); again(); });
    }

    // ---- the pictures ----

    const XLINK = "http://www.w3.org/1999/xlink";
    function pictures(root) {
        const list = [];
        root.querySelectorAll("img[src], image, input[src]").forEach((el) => {
            const name = el.localName === "image" ? "href" : "src";
            const at = memberOf(el.getAttribute(name) || el.getAttributeNS(XLINK, "href"));
            if (!at) return;
            el.removeAttribute(name);
            el.removeAttributeNS(XLINK, "href");
            list.push({ el, name, path: at[0] });
        });
        return list;
    }
    // From the place where the person is on, then what is before it; past the first few only once the page is shown
    async function load(list, root) {
        const from = anchor && anchor.node.isConnected ? list.findIndex((one) => anchor.node.compareDocumentPosition(one.el) & Node.DOCUMENT_POSITION_FOLLOWING || one.el === anchor.node) : 0;
        const ordered = from > 0 ? list.slice(from).concat(list.slice(0, from).reverse()) : list;
        await Promise.all(ordered.map(async (one, n) => {
            const url = await blobUrl(one.path, "part", n > 5);
            if (!url || !root.isConnected) return;
            const done = new Promise((resolve) => ["load", "error"].forEach((type) => one.el.addEventListener(type, resolve, { once: true })));
            one.el.setAttribute(one.name, url);
            await done;
            again();
        }));
    }

    // ---- the layout ----

    const important = (rules) => Object.entries(rules).map(([name, value]) => name + ":" + value + "!important").join(";");
    const FONTS = { sans: "'m-book-sans', sans-serif", serif: "Georgia, 'Noto Serif', 'Times New Roman', serif" };
    const MARGINS = { narrow: [0.025, 46], normal: [0.06, 38], wide: [0.11, 31] };

    function rulesOf(natural, width, height) {
        const colors = view.colors, size = view.size / 100;
        const font = natural.fontSize * size;
        const [share, most] = MARGINS[view.margin] || MARGINS.normal;
        const isVertical = natural.isVertical;
        const [long, across] = isVertical ? [height, width] : [width, height];
        let side = Math.max(14, Math.round(long * share));
        // two columns where each has room for some forty letters
        const count = !view.isPaged || isVertical ? 1 : view.columns || (width > height * 0.9 && width / 2 - 2 * side >= Math.max(300, 19 * font) ? 2 : 1);
        if (count === 1 || !view.isPaged) side = Math.max(side, Math.floor((long - most * font) / 2));
        else side = Math.max(side, Math.floor((long / 2 - most * font) / 2));
        const edge = Math.max(12, Math.min(40, Math.round(across * 0.04)));
        const all = [];
        const base = { "box-sizing": "border-box", margin: "0", border: "0", position: "static", "max-width": "none", "max-height": "none", "min-width": "0", "min-height": "0",
            "font-size": font + "px", "overflow-wrap": "break-word", "writing-mode": natural.writingMode, direction: natural.direction, "--m-book-size": size,
            "background-color": colors.ground, "scrollbar-color": "color-mix(in srgb, " + colors.text + " 35%, transparent) transparent", "text-size-adjust": "none", "-webkit-text-size-adjust": "none" };
        if (view.isPaged) Object.assign(base, { width: width + "px", height: height + "px", overflow: "hidden", "column-width": Math.floor(long / count - 2 * side) + "px", "column-count": "auto", "column-gap": 2 * side + "px",
            "column-fill": "auto", "column-rule": "0", padding: isVertical ? side + "px " + edge + "px" : edge + "px " + side + "px", "touch-action": "pinch-zoom", "overscroll-behavior": "none" });
        else Object.assign(base, { width: "auto", height: "auto", columns: "auto", padding: isVertical ? side + "px 24px" : "24px " + side + "px 40px", overflow: "auto", [isVertical ? "overflow-y" : "overflow-x"]: "hidden" });
        all.push(":root:root{" + important(base) + "}", ":root{color:" + colors.text + ";color-scheme:" + (colors.isDark ? "dark" : "light") + "}");
        all.push(":root:root>body{" + important({ margin: "0", padding: "0", border: "0", width: "auto", height: "auto", "max-width": "none", "max-height": "none", columns: "auto", overflow: "visible", position: "static", "background-color": "transparent", "background-image": "none" }) + "}");
        // what is in one piece is no larger than a screen
        const high = across - 2 * edge, broad = long - 2 * side - (count === 2 ? long / 2 : 0);
        all.push("img,svg,image{" + important({ "object-fit": "contain", "break-inside": "avoid", "box-sizing": "border-box" }) + "}",
            ":not(svg)>img,:not(svg)>svg{" + important(isVertical ? { "max-height": broad + "px", "max-width": high + "px" } : { "max-width": "100%", "max-height": (view.isPaged ? high : Math.max(200, window.innerHeight - 40)) + "px" }) + "}");
        all.push("pre{white-space:pre-wrap!important}", "x-removed{display:none!important}", "x-part[data-moqui-was=form],x-part[data-moqui-was=noscript]{display:block}",
            "a[href],[data-moqui-href]{cursor:pointer}", "[data-moqui-href]{text-decoration:underline}", ":focus-visible{outline:2px solid " + colors.link + "!important;outline-offset:2px}",
            "::selection{background:" + colors.selection + "}");
        if (!colors.isOwn) all.push("body,body *:not(svg):not(svg *){" + important({ color: "inherit", "background-color": "transparent", "border-color": "color-mix(in srgb, currentColor 40%, transparent)", "text-shadow": "none" }) + "}",
            ":root:root>body{color:" + colors.text + "!important}", "body a[href],body [data-moqui-href]{color:" + colors.link + "!important}");
        if (FONTS[view.family]) all.push("body,body *:not(code):not(pre):not(kbd):not(samp):not(math *):not(svg *){font-family:" + FONTS[view.family] + "!important}");
        if (view.line) all.push("body,body :is(p,li,div,dd,dt,blockquote,td,th,span,a,em,strong,i,b){line-height:" + view.line + "!important}");
        all.push("body,body *{" + important({ hyphens: view.isHyphenated ? "auto" : "manual", "-webkit-hyphens": view.isHyphenated ? "auto" : "manual" }) + "}");
        all.push(...markRules(colors));
        return { rules: all, side, count };
    }
    // a page of a fixed layout has its own size, and is scaled from outside
    const fixedRules = ({ width, height }) => [":root:root{" + important({ margin: "0", padding: "0", width: width + "px", height: height + "px", overflow: "hidden", position: "relative", "background-color": "#fff", "color-scheme": "light" }) + "}",
        "body{margin:0}", ".m-book-drawing,.m-book-drawing>svg{display:block;width:100%;height:100%;margin:0}", "x-removed{display:none!important}", "a[href],[data-moqui-href]{cursor:pointer}"].concat(markRules(view.colors));
    const markRules = (colors) => Object.entries(colors.marks).map(([name, color]) => "::highlight(m-book-" + name + "){background-color:" + color + "}")
        .concat("::highlight(m-book-noted){text-decoration:underline dotted 2px}", "::highlight(m-book-find){background-color:" + colors.find + "}", "::highlight(m-book-found){background-color:" + colors.found + ";color:#000}");

    // The place of a rectangle along the text, from its start
    const startOf = (rect) => (laid.axis === "y" ? rect.top + window.scrollY : laid.axis === "x" ? rect.left + window.scrollX : laid.size - rect.right - window.scrollX);
    const endOf = (rect) => (laid.axis === "y" ? rect.bottom + window.scrollY : laid.axis === "x" ? rect.right + window.scrollX : laid.size - rect.left - window.scrollX);
    const at = () => Math.abs(laid.axis === "y" ? window.scrollY : window.scrollX);
    const scrollTo = (value) => {
        ownScroll = Date.now();
        window.scrollTo({ left: laid.axis === "y" ? 0 : laid.axis === "x" ? value : -value, top: laid.axis === "y" ? value : 0, behavior: "instant" });
    };
    const screens = () => (view.isPaged ? laid.screens : Math.max(1, Math.ceil(laid.total / laid.size - 0.02)));
    const screenAt = (value) => Math.max(0, Math.min(screens() - 1, Math.floor((value + 1) / laid.size)));

    // What the book says of its own text, once its styles are there and before the reader's are
    let natural = null, end = null;
    function measureNatural() {
        const root = document.documentElement, body = document.body;
        const own = window.getComputedStyle(body), outer = window.getComputedStyle(root);
        const isVertical = /^vertical/.test(own.writingMode);
        natural = { fontSize: parseFloat(outer.fontSize) || 16, isVertical, writingMode: own.writingMode, direction: own.direction === "rtl" ? "rtl" : outer.direction };
        end = document.createElementNS("http://www.w3.org/1999/xhtml", "div");
        end.setAttribute("aria-hidden", "true");
    }
    function layout() {
        const width = window.innerWidth, height = window.innerHeight;
        if (!page || !natural || !width || !height) return false;
        if (page.size) {
            sheet.replaceSync(fixedRules(page.size).join("\n"));
            laid = { axis: "y", size: page.size.height, total: page.size.height, screens: 1, count: 1, width, height };
            return true;
        }
        const made = rulesOf(natural, width, height);
        sheet.replaceSync(made.rules.join("\n"));
        const isRtl = natural.direction === "rtl";
        const axis = view.isPaged ? (natural.isVertical ? "y" : isRtl ? "-x" : "x") : natural.isVertical ? (natural.writingMode === "vertical-lr" ? "x" : "-x") : "y";
        laid = { axis, size: axis === "y" ? height : width, count: made.count, width, height, screens: 1, total: 1 };
        end.remove();
        const range = document.createRange();
        range.selectNodeContents(document.body);
        const rect = range.getBoundingClientRect();
        const last = rect.width || rect.height ? endOf(rect) : 0;
        if (view.isPaged) {
            laid.screens = Math.max(1, Math.ceil((last - 2) / laid.size));
            laid.total = laid.screens * laid.size;
            // the last screen is whole, also where its second column is empty
            Object.assign(end.style, { position: "absolute", width: "1px", height: "1px", top: axis === "y" ? laid.total - 1 + "px" : "0", left: axis === "-x" ? "auto" : axis === "x" ? laid.total - 1 + "px" : "0", right: axis === "-x" ? laid.total - 1 + "px" : "auto" });
            document.documentElement.appendChild(end);
        } else laid.total = Math.max(1, axis === "y" ? document.scrollingElement.scrollHeight : document.scrollingElement.scrollWidth);
        places = null;
        return true;
    }

    // ---- where something is ----

    const SEEN = new Set(["img", "svg", "math", "hr", "image"]);
    function collect() {
        nodes = [];
        const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_ELEMENT | NodeFilter.SHOW_TEXT, { acceptNode(node) {
            if (node.nodeType === 3) return /\S/.test(node.data) ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_SKIP;
            const name = node.localName;
            if (name === "x-removed" || name === "style") return NodeFilter.FILTER_REJECT;
            return SEEN.has(name) ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_SKIP;
        } });
        for (let node = walker.nextNode(); node; node = walker.nextNode()) nodes.push(node);
    }
    const probe = document.createRange();
    // [start, end] along the text of a node, or of a part of its text; null when it is not to be seen
    const spanOf = (node, from, to) => {
        let rects;
        if (node.nodeType === 3) {
            probe.setStart(node, from || 0);
            probe.setEnd(node, to === undefined ? node.length : to);
            rects = probe.getClientRects();
        } else rects = node.getClientRects();
        let start = Infinity, last = -Infinity;
        for (const rect of rects) { if (rect.width || rect.height) { start = Math.min(start, startOf(rect)); last = Math.max(last, endOf(rect)); } }
        return last === -Infinity ? null : [start, last];
    };
    // The blank at which a line was broken belongs to neither line: a place is at the word after it
    const pastBlanks = (node, offset) => { let n = offset; while (n < node.length && /\s/.test(node.data[n])) n++; return n < node.length ? n : offset; };
    // The first text or picture that ends after a place, as {node, offset}: a search by halves, as text runs along the columns
    function firstAfter(value) {
        let low = 0, high = nodes.length;
        while (low < high) {
            const middle = (low + high) >> 1;
            let n = middle, span = null;
            while (n < high && !(span = spanOf(nodes[n]))) n++;
            if (!span) { high = middle; continue; }
            if (span[1] > value + 1) high = middle; else low = n + 1;
        }
        const node = nodes[low];
        if (!node) return nodes.length ? { node: nodes[nodes.length - 1], offset: 0 } : null;
        if (node.nodeType !== 3) return { node, offset: 0 };
        let from = 0, to = node.length;
        while (from < to) {
            const middle = (from + to) >> 1;
            let n = middle, span = null;
            while (n < to && !(span = spanOf(node, n, n + 1))) n++;
            if (!span) { to = middle; continue; }
            if (span[1] > value + 1) to = middle; else from = n + 1;
        }
        return { node, offset: pastBlanks(node, Math.min(from, node.length)) };
    }
    const spotSpan = (spot) => {
        if (!spot || !spot.node.isConnected) return null;
        const { node, offset } = spot;
        if (node.nodeType !== 3) return spanOf(node) || (node.firstChild ? spotSpan({ node: node.firstChild, offset: 0 }) : null);
        const from = pastBlanks(node, Math.min(offset, Math.max(0, node.length - 1)));
        return spanOf(node, from, from + 1) || spanOf(node, from) || spanOf(node);
    };
    const cfiOf = (spot) => {
        const range = document.createRange();
        try { range.setStart(spot.node, spot.node.nodeType === 3 ? spot.offset : 0); return joined(range); } catch (err) { return ""; }
    };
    const joined = (range) => { range = range.cloneRange(); return Foliate.joinIndir(page.base, Foliate.fromRange(range)); };
    // The range of a position in this page, or null
    const rangeOf = (cfi) => {
        try {
            const parts = Foliate.parse(cfi);
            // what comes before the first ! is the page itself
            if (parts.parent) parts.parent.shift(); else parts.shift();
            return Foliate.toRange(document, parts);
        } catch (err) { return null; }
    };
    const bare = (text) => text.replace(/\s+/g, " ");
    const textFrom = (spot, most) => {
        let text = "", n = nodes.indexOf(spot.node);
        if (n < 0) return "";
        if (spot.node.nodeType === 3) { text = spot.node.data.slice(spot.offset, spot.offset + most * 4); n++; }
        for (; n < nodes.length && bare(text).length < most; n++) if (nodes[n].nodeType === 3) text += (/\s$/.test(text) || nodes[n].parentNode === nodes[n - 1]?.parentNode ? "" : " ") + nodes[n].data.slice(0, most * 4);
        return bare(text).trim().slice(0, most);
    };
    // Where a text is, whatever its blanks: of several places the one nearest to `near`
    function findText(text, near) {
        const squeezed = (one) => one.replace(/\s+/g, "");
        const wanted = squeezed(text);
        if (wanted.length < 8) return null;
        const starts = [];
        let all = "";
        nodes.forEach((node) => { starts.push(all.length); if (node.nodeType === 3) all += squeezed(node.data); });
        const from = near ? starts[Math.max(0, nodes.indexOf(near.node))] || 0 : 0;
        let best = -1;
        for (let found = all.indexOf(wanted); found >= 0; found = all.indexOf(wanted, found + 1)) if (best < 0 || Math.abs(found - from) < Math.abs(best - from)) best = found;
        if (best < 0) return null;
        let n = nodes.length - 1;
        while (n > 0 && (starts[n] > best || nodes[n].nodeType !== 3)) n--;
        let left = best - starts[n], offset = 0;
        const data = nodes[n].data;
        while (offset < data.length && (left > 0 || /\s/.test(data[offset]))) { if (!/\s/.test(data[offset])) left--; offset++; }
        return { node: nodes[n], offset };
    }
    const named = (fragment) => document.getElementById(fragment) || Array.from(document.querySelectorAll("a[name]")).find((one) => one.getAttribute("name") === fragment) || null;
    const spotOfRange = (range) => {
        let { startContainer: node, startOffset: offset } = range;
        if (node.nodeType !== 3 && node.childNodes[offset]) { node = node.childNodes[offset]; offset = 0; }
        return { node, offset: node.nodeType === 3 ? offset : 0 };
    };

    // The place to go to: {spot, value, how}
    function resolve(to) {
        const by = (spot, how) => { const span = spotSpan(spot); return span ? { spot, value: span[0], how } : null; };
        if (to.cfi) {
            const range = rangeOf(to.cfi), spot = range && spotOfRange(range);
            // where the book may have changed, only a place that still has the text counts
            if (to.text && to.isChanged) {
                if (spot && textFrom(spot, 40).slice(0, 24) === bare(to.text).trim().slice(0, 24)) return by(spot, "cfi");
                const found = findText(to.text, spot);
                return found ? by(found, "text") : null;
            }
            const found = spot && by(spot, "cfi");
            if (found) return found;
        }
        if (to.fragment) {
            const el = named(to.fragment), found = el && by({ node: el, offset: 0 }, "fragment");
            if (found) return found;
        }
        if (to.edge === "end") return { value: laid.total - 1, how: "edge" };
        if (to.share > 0) return { value: Math.min(laid.total - 1, to.share * laid.total), how: "share" };
        return { value: 0, how: to.edge ? "edge" : "start" };
    }

    // ---- going there ----

    let turning = 0, goal = 0, isTurning = false;
    function moveTo(value, isSmooth) {
        window.cancelAnimationFrame(turning);
        const from = at(), long = value - from, begin = window.performance.now();
        goal = value;
        if (!isSmooth || !view.isMoving || Math.abs(long) < 2 || Math.abs(long) > laid.size * 1.5) { isMoving = false; scrollTo(value); return Promise.resolve(); }
        isMoving = true;
        return new Promise((resolve) => {
            const step = (now) => {
                const share = Math.min(1, Math.max(0, (now - begin) / REST));
                scrollTo(from + long * (1 - (1 - share) * (1 - share)));
                if (share < 1) turning = window.requestAnimationFrame(step); else { isMoving = false; resolve(); }
            };
            turning = window.requestAnimationFrame(step);
        });
    }
    const go = (to, reason) => {
        const found = resolve(to);
        if (!found) { say({ t: "place", isLost: true, reason }); return; }
        anchor = found.spot || null;
        moveTo(view.isPaged ? screenAt(found.value) * laid.size : Math.min(Math.max(0, found.value - (found.how === "edge" || found.how === "start" ? 0 : 24)), Math.max(0, laid.total - laid.size)), false);
        if (!anchor) anchor = firstAfter(at());
        report(reason, found.how);
    };
    const turn = (by, reason) => {
        // a turn during the one before goes on from where that leads
        const now = isMoving ? goal : at();
        let moved = null;
        if (view.isPaged) {
            const next = Math.round(now / laid.size) + by;
            if (next < 0 || next >= laid.screens) { say({ t: "edge", by }); return; }
            moved = moveTo(next * laid.size, reason !== "key");
        } else {
            const room = laid.total - laid.size, step = laid.size - Math.min(60, laid.size * 0.1);
            if (page.size || (by > 0 && now >= room - 2) || (by < 0 && now <= 2)) { say({ t: "edge", by }); return; }
            moved = moveTo(Math.max(0, Math.min(room, now + by * step)), true);
        }
        // a picture that comes meanwhile has the page laid out again where the turn leads, not where it began
        isTurning = true;
        anchor = firstAfter(goal) || anchor;
        moved.then(() => settle("turn"));
    };
    // after a move of the person's: the place is what they see now
    const settle = (reason) => { if (!laid || isMoving) return; isTurning = false; anchor = firstAfter(at()) || anchor; report(reason); };

    function report(reason, how) {
        const now = at(), last = screens();
        const spot = view.isPaged || !anchor ? firstAfter(now) : anchor;
        if (!places) places = (page.ids || []).map((id) => { const el = named(id), span = el && spotSpan({ node: el, offset: 0 }); return span ? { id, value: span[0] } : null; }).filter(Boolean);
        const passed = places.filter((one) => one.value <= now + laid.size * (laid.count === 2 ? 0.98 : 0.6)).sort((a, b) => a.value - b.value);
        const until = nodes.length ? firstAfter(Math.min(laid.total - 1, now + laid.size - 1)) : null;
        say({ t: "place", reason, how, cfi: spot ? cfiOf(spot) : Foliate.joinIndir(page.base, "epubcfi(/4)"), until: until ? cfiOf(until) : "", text: spot ? textFrom(spot, 80) : "", isWhole: now + laid.size >= laid.total - 2,
            screen: view.isPaged ? Math.round(now / laid.size) : Math.min(last - 1, Math.round(now / laid.size)), screens: last, share: Math.min(1, now / laid.total), ids: passed.map((one) => one.id).slice(-60), isVertical: natural.isVertical });
    }

    // The layout again, in the same place
    let relay = 0;
    const again = () => { window.clearTimeout(relay); relay = window.setTimeout(relayout, 40); };
    function relayout() {
        if (!laid || !layout()) return;
        const span = spotSpan(anchor);
        const value = span ? span[0] : at();
        moveTo(view.isPaged ? screenAt(value) * laid.size : span ? Math.max(0, value - 24) : value, false);
        report(isTurning ? "turn" : "layout");
        isTurning = false;
    }

    // ---- marks and what is found ----

    const marks = { note: [], find: [] };
    function draw(kind, list) {
        marks[kind] = list.map((one) => ({ id: one.id, color: one.color, isNoted: one.isNoted, range: rangeOf(one.cfi) })).filter((one) => one.range && !one.range.collapsed);
        if (!window.CSS || !window.CSS.highlights) return;
        const groups = kind === "find" ? { find: marks.find.filter((one) => one.id !== "found"), found: marks.find.filter((one) => one.id === "found") }
            : Object.fromEntries(Object.keys(view.colors.marks).map((name) => [name, marks.note.filter((one) => one.color === name)]).concat([["noted", marks.note.filter((one) => one.isNoted)]]));
        Object.entries(groups).forEach(([name, some]) => {
            if (some.length) window.CSS.highlights.set("m-book-" + name, Object.assign(new window.Highlight(...some.map((one) => one.range)), { priority: name === "found" ? 2 : name === "find" ? 1 : 0 }));
            else window.CSS.highlights.delete("m-book-" + name);
        });
    }
    const rectOf = (range) => {
        const seen = Array.from(range.getClientRects()).filter((one) => one.right > 0 && one.left < laid.width && one.bottom > 0 && one.top < laid.height);
        const one = seen.length ? seen : [range.getBoundingClientRect()];
        return { left: Math.min(...one.map((r) => r.left)), top: Math.min(...one.map((r) => r.top)), right: Math.max(...one.map((r) => r.right)), bottom: Math.max(...one.map((r) => r.bottom)) };
    };
    const markAt = (x, y) => marks.note.slice().reverse().find((one) => Array.from(one.range.getClientRects()).some((r) => x >= r.left - 2 && x <= r.right + 2 && y >= r.top && y <= r.bottom));

    // ---- selecting ----

    let selecting = 0, isDown = false, hasSelection = false;
    const selected = () => { const now = window.getSelection(); return now && now.rangeCount && !now.isCollapsed && /\S/.test(String(now)) ? now.getRangeAt(0) : null; };
    const onSelection = () => {
        window.clearTimeout(selecting);
        selecting = window.setTimeout(() => {
            if (isDown || !page) return;
            const range = selected();
            if (!range && !hasSelection) return;
            hasSelection = !!range;
            say(range ? { t: "select", cfi: joined(range), text: String(window.getSelection()).slice(0, 20000), rect: rectOf(range) } : { t: "select" });
        }, 150);
    };

    // ---- links ----

    const NS_OPS = "http://www.idpf.org/2007/ops";
    async function follow(link, event) {
        const outside = link.getAttribute("data-moqui-href");
        if (outside) { say({ t: "out", href: outside }); return; }
        const href = link.getAttribute("href") || link.getAttributeNS(XLINK, "href") || "";
        const to = href.startsWith("#") ? [page.path, decode(href.slice(1))] : memberOf(href);
        if (!to) return;
        const isNote = /(^|\s)noteref(\s|$)/.test(link.getAttributeNS(NS_OPS, "type") || link.getAttribute("epub:type") || "") || /doc-noteref/.test(link.getAttribute("role") || "");
        const text = isNote && to[1] ? await noteText(to).catch(() => "") : "";
        if (text) say({ t: "note", text, path: to[0], fragment: to[1] });
        else say({ t: "link", path: to[0], fragment: to[1] });
        if (event && event.detail === 0) window.getSelection().removeAllRanges();
    }
    const decode = (text) => { try { return decodeURIComponent(text); } catch (err) { return text; } };
    async function noteText([path, fragment]) {
        let from = document;
        if (path !== page.path) {
            const found = await member(path, "page");
            if (!found || !found.text) return "";
            from = new window.DOMParser().parseFromString(found.text, "application/xhtml+xml");
        }
        let el = from.getElementById(fragment);
        // an id on the number alone: the paragraph it is in
        while (el && el.parentElement && el.localName !== "body" && bare(el.textContent).trim().length < 8) el = el.parentElement;
        return el && el.localName !== "body" ? bare(el.textContent).trim().slice(0, 4000) : "";
    }

    // ---- pointers and keys ----

    let press = null;
    const linkOf = (target) => { const el = target && target.closest ? target : target && target.parentElement; return el && el.closest ? el.closest("a, [data-moqui-href]") : null; };
    const forward = () => (page.isRtl ? -1 : 1);
    function onDown(event) {
        if (!event.isPrimary) { press = null; return; }
        isDown = true;
        press = { x: event.clientX, y: event.clientY, at: Date.now(), from: laid ? at() : 0, isTouch: event.pointerType !== "mouse", drag: 0, hadSelection: !!selected() };
    }
    function onMove(event) {
        if (!press || !press.isTouch || !view.isPaged || page.size || selected()) return;
        const dx = event.clientX - press.x, dy = event.clientY - press.y;
        if (!press.drag && Math.abs(dx) < 10) return;
        if (!press.drag && Math.abs(dy) > Math.abs(dx)) { press = null; return; }
        press.drag = dx;
        if (laid.axis !== "y") scrollTo(Math.max(0, Math.min(laid.total - laid.size, press.from - dx * (laid.axis === "x" ? 1 : -1))));
    }
    function onUp(event) {
        isDown = false;
        const was = press;
        press = null;
        onSelection();
        if (!was || event.type === "pointercancel" || !laid) { if (was && was.drag && laid) moveTo(was.from, true); return; }
        const dx = event.clientX - was.x, dy = event.clientY - was.y;
        const isSwipe = was.isTouch && !selected() && Math.abs(dx) > Math.abs(dy) * 1.5 && (Math.abs(dx) > laid.width * 0.18 || (Math.abs(dx) > 28 && Date.now() - was.at < 300));
        if (isSwipe && (view.isPaged || page.size)) {
            const by = (dx < 0 ? 1 : -1) * (laid.axis === "-x" ? -1 : laid.axis === "x" ? 1 : forward());
            const next = Math.round(was.from / laid.size) + by;
            if (page.size || next < 0 || next >= laid.screens) { moveTo(was.from, false); say({ t: "edge", by }); return; }
            moveTo(next * laid.size, true).then(() => settle("turn"));
            return;
        }
        if (was.drag) { moveTo(was.from, true); return; }
        if (Math.hypot(dx, dy) > 8 || Date.now() - was.at > 500 || event.button || linkOf(event.target) || selected() || was.hadSelection) return;
        const mark = markAt(event.clientX, event.clientY);
        if (mark) say({ t: "mark", id: mark.id, rect: rectOf(mark.range) });
        else say({ t: "tap", x: event.clientX / laid.width, isTouch: was.isTouch });
    }
    // The ways of a mouse and a trackpad over screens: one turn for one push
    let pushed = 0, pushedAt = 0, turnedAt = 0;
    function onWheel(event) {
        if (!laid || event.ctrlKey) return;
        const long = Math.abs(event.deltaY) >= Math.abs(event.deltaX) ? event.deltaY : event.deltaX * (laid.axis === "-x" ? -1 : 1);
        const now = Date.now(), isEdge = !view.isPaged && ((long > 0 && at() >= laid.total - laid.size - 2) || (long < 0 && at() <= 2));
        if (!view.isPaged && !isEdge) { pushed = 0; return; }
        if (view.isPaged) event.preventDefault();
        if (now - pushedAt > 250) pushed = 0;
        pushedAt = now;
        pushed += event.deltaMode ? long * 20 : long;
        if (Math.abs(pushed) < (isEdge ? 260 : 40) || now - turnedAt < 280) return;
        turnedAt = now;
        const by = pushed > 0 ? 1 : -1;
        pushed = 0;
        turn(by, "wheel");
    }
    function onKey(event) {
        if (!laid || event.defaultPrevented || event.isComposing) return;
        const { key } = event, plain = !event.ctrlKey && !event.metaKey && !event.altKey;
        const link = key === "Enter" && linkOf(event.target);
        if (link) { event.preventDefault(); follow(link, event); return; }
        // shift and an arrow select
        if (plain && !(event.shiftKey && /^Arrow/.test(key))) {
            const isDownward = view.isPaged || page.size, by = { ArrowRight: forward(), ArrowLeft: -forward(), PageDown: 1, PageUp: -1, " ": event.shiftKey ? -1 : 1, ArrowDown: isDownward ? 1 : 0, ArrowUp: isDownward ? -1 : 0 }[key];
            if (by) { event.preventDefault(); if (!event.repeat || view.isPaged) turn(by, "key"); return; }
            if (key === "Home" || key === "End") { event.preventDefault(); go({ edge: key === "Home" ? "start" : "end" }, "go"); return; }
        }
        const isOurs = plain ? /^([bcfs+\-=/]|Escape)$/i.test(key) : /^(f|Home|End)$/i.test(key) && !event.altKey;
        if (!isOurs) return;
        event.preventDefault();
        say({ t: "key", key, ctrlKey: event.ctrlKey || event.metaKey, shiftKey: event.shiftKey });
    }

    function listen() {
        const on = (target, type, run, more) => target.addEventListener(type, run, Object.assign({ capture: true }, more));
        on(document, "click", (event) => { const link = linkOf(event.target); if (!link) return; event.preventDefault(); if (!selected()) follow(link, event); });
        ["auxclick", "dragstart"].forEach((type) => on(document, type, (event) => { if (linkOf(event.target)) event.preventDefault(); }));
        on(document, "pointerdown", onDown);
        on(document, "pointermove", onMove, { passive: true });
        on(document, "pointerup", onUp);
        on(document, "pointercancel", onUp);
        on(document, "selectionchange", onSelection);
        on(document, "keydown", onKey);
        on(window, "wheel", onWheel, { passive: false });
        on(window, "resize", () => { if (laid && (window.innerWidth !== laid.width || window.innerHeight !== laid.height)) again(); });
        // a browser scrolls to what has the focus, and a screen reader as it reads on: whole screens stay whole
        let resting = 0;
        on(window, "scroll", () => {
            if (!laid || Date.now() - ownScroll < 60 || isMoving) return;
            window.clearTimeout(resting);
            resting = window.setTimeout(() => {
                if (isDown || isMoving) return;
                if (view.isPaged) {
                    const focus = document.activeElement, span = focus && focus !== document.body && spotSpan({ node: focus, offset: 0 });
                    const near = Math.round(at() / laid.size), wanted = span && Math.abs(screenAt(span[0]) - near) <= 1 ? screenAt(span[0]) : near;
                    scrollTo(Math.min(wanted, laid.screens - 1) * laid.size);
                }
                settle("turn");
            }, 120);
        });
    }

    // ---- the page ----

    const sizeOf = (root) => {
        const say = root.querySelector('meta[name="viewport"]'), text = say ? say.getAttribute("content") || "" : "";
        const [width, height] = ["width", "height"].map((name) => parseFloat((new RegExp(name + "\\s*=\\s*([\\d.]+)").exec(text) || [])[1]));
        if (width && height) return { width, height };
        const drawing = root.localName === "svg" ? root : root.querySelector("body > svg");
        const box = drawing && (drawing.getAttribute("viewBox") || "").trim().split(/[\s,]+/).map(Number);
        return box && box[2] > 0 && box[3] > 0 ? { width: box[2], height: box[3] } : null;
    };
    async function show(message) {
        if (page) return;
        const begin = window.performance.now();
        page = message.page;
        view = message.view;
        const parsed = new window.DOMParser().parseFromString(String(page.text), page.isDrawing ? "image/svg+xml" : "application/xhtml+xml");
        page.text = "";
        let root = parsed.documentElement;
        if (parsed.getElementsByTagName("parsererror").length || !root) { say({ t: "failed", why: "markup" }); return; }
        const own = page.isFixed || page.isDrawing ? sizeOf(root) || page.size || { width: 1000, height: 1400 } : null;
        page.size = own && { width: Math.min(20000, Math.round(own.width)), height: Math.min(20000, Math.round(own.height)) };
        if (root.localName === "svg") {
            const outer = parsed.implementation.createDocument("http://www.w3.org/1999/xhtml", "html", null), body = outer.createElementNS("http://www.w3.org/1999/xhtml", "body");
            body.setAttribute("class", "m-book-drawing");
            body.appendChild(outer.adoptNode(root));
            outer.documentElement.append(outer.createElementNS("http://www.w3.org/1999/xhtml", "head"), body);
            root = outer.documentElement;
        }
        if (!Array.from(root.children).some((el) => el.localName === "body")) root.appendChild(root.ownerDocument.createElementNS("http://www.w3.org/1999/xhtml", "body"));
        if (page.size) say({ t: "size", width: page.size.width, height: page.size.height });
        // the server takes these out (docs/interfaces/Books.md); the policy would stop what they ask for too
        root.querySelectorAll("meta[http-equiv], base, script").forEach((el) => el.remove());
        const list = pictures(root);
        root.querySelectorAll("[data-moqui-href]").forEach((el) => { el.setAttribute("tabindex", "0"); el.setAttribute("role", "link"); });
        const language = root.getAttribute("lang") || root.getAttributeNS("http://www.w3.org/XML/1998/namespace", "lang") || page.language;
        if (language) root.setAttribute("lang", language);
        await styles(root);
        document.replaceChild(document.adoptNode(root), document.documentElement);
        listen();
        measureNatural();
        document.adoptedStyleSheets = [sheet];
        collect();
        // a frame has its size before it has a page
        for (let n = 0; n < 100 && !layout(); n++) await new Promise((resolve) => window.setTimeout(resolve, 20));
        if (!laid) { say({ t: "failed", why: "size" }); return; }
        Object.entries(message.marks || {}).forEach(([kind, some]) => draw(kind, some));
        const first = load(list, root);
        // a page of pictures is shown with them
        if (page.size || (list.length && nodes.length < 40)) await Promise.race([first, new Promise((resolve) => window.setTimeout(resolve, 1500))]);
        layout();
        say({ t: "laid", ms: Math.round(window.performance.now() - begin) });
        go(message.at || {}, "open");
        document.fonts.addEventListener("loadingdone", again);
    }

    window.addEventListener("message", function onPort(event) {
        if (port || event.source !== window.parent || !event.data || event.data.t !== "port" || !event.ports[0]) return;
        window.removeEventListener("message", onPort);
        port = event.ports[0];
        port.onmessage = ({ data }) => {
            if (data.t === "show") show(data).catch((err) => { console.error("The page of the book", err); say({ t: "failed", why: String((err && err.message) || err).slice(0, 200) }); });
            else if (data.t === "member") { const done = needs.get(data.id); needs.delete(data.id); if (done) done(data.text !== undefined || data.bytes ? data : null); }
            else if (data.t === "fonts") data.list.forEach((one) => { const face = new window.FontFace(one.family, one.bytes, { style: one.style, weight: "200 800", unicodeRange: one.range }); document.fonts.add(face); face.load().then(again, () => {}); });
            else if (!laid) return;
            else if (data.t === "view") { view = data.view; relayout(); draw("note", data.marks || []); }
            else if (data.t === "go") go(data.at, data.reason || "go");
            else if (data.t === "turn") turn(data.by, data.reason);
            else if (data.t === "marks") draw(data.kind, data.list);
            else if (data.t === "unselect") { window.getSelection().removeAllRanges(); }
        };
        say({ t: "ready" });
    });
})();
